import SwiftUI
import UIKit
import DuneKit
import DuneRender
import DuneUI
import DuneCards
import DuneA2UI

/// Which view a fixed-height transcript row draws.
enum ChatRowKind {
    case message(TranscriptEntry, isBotMessage: Bool)
    case reasoning(TranscriptEntry)
    case tool(TranscriptEntry)
    case toolRun(ToolRun)
    case system(TranscriptEntry)
    case card(TranscriptEntry, CardRef, Int)
    case streaming
    case compactionNotice(String)
    case pendingRequests
    case earlierHistory
}

/// One premeasured transcript row. The table only reads `layout.height`; the cell only hosts the
/// view for `kind`. There is no self-sizing measurement pass between the two.
struct ChatRowModel: Identifiable {
    let id: String
    let kind: ChatRowKind
    let fingerprint: String
    let layoutFingerprint: String
    let layout: ChatRowLayout
    let anchorIDs: [String]

    var height: CGFloat { layout.height }
    var isBubble: Bool {
        switch kind {
        case .message: return true
        default: return false
        }
    }
}

/// Expansion state shared by the row model and the row view, so a disclosure changes the
/// precomputed row height instead of a view reporting its own proposal back to the table.
final class ChatExpansionStore: ObservableObject {
    @Published var collapsedReasoning: Set<String> = []
    @Published var expandedTools: Set<String> = []
    @Published var expandedToolRuns: Set<String> = []
    @Published var collapsedCommentary: Set<String> = []
    @Published var expandedBodies: Set<String> = []

    func toggleReasoning(_ id: String) {
        if collapsedReasoning.contains(id) { collapsedReasoning.remove(id) }
        else { collapsedReasoning.insert(id) }
    }

    func toggleTool(_ id: String) {
        if expandedTools.contains(id) { expandedTools.remove(id) }
        else { expandedTools.insert(id) }
    }

    func toggleToolRun(_ id: String) {
        if expandedToolRuns.contains(id) { expandedToolRuns.remove(id) }
        else { expandedToolRuns.insert(id) }
    }

    func toggleCommentary(_ id: String) {
        if collapsedCommentary.contains(id) { collapsedCommentary.remove(id) }
        else { collapsedCommentary.insert(id) }
    }

    func toggleBody(_ id: String) {
        if expandedBodies.contains(id) { expandedBodies.remove(id) }
        else { expandedBodies.insert(id) }
    }
}

/// Everything the row model needs that is not the transcript itself.
struct ChatRowBuildConfiguration: Equatable {
    var rowWidth: CGFloat
    var botID: String
    var selectedSessionID: String?
    var cardsEnabled: Bool
    var a2uiEnabled: Bool
    var reactions: [String: String] = [:]
    var cardStates: [String: CardLoader.State] = [:]
    var botProfileAliases: [String: String] = [:]
    var collapsedReasoning: Set<String> = []
    var expandedTools: Set<String> = []
    var expandedToolRuns: Set<String> = []
    var collapsedCommentary: Set<String> = []
    var expandedBodies: Set<String> = []
    var runningToolIDs: Set<String> = []
    var isStreaming: Bool = false
    var transcriptGeneration: UInt64 = 0
    var selectedSearchID: String? = nil
    var readAloudEntryID: String? = nil
    var streamingText: String = ""
    var liveToolPhrase: String? = nil
    var compactionNotice: String? = nil
    var pendingRequestsVisible: Bool = false
    var pendingCount: Int = 0
    var hasEarlierHistory: Bool = false
    var loadingEarlier: Bool = false
    var historyTotal: Int = 0
    var earlierAnchorID: String? = nil
    var measurementEnvironment: ChatRowMeasurementEnvironment = .current()

    /// Only inputs used by the historical projection participate in its cache key. Keep
    /// isStreaming, search, reactions, card/expansion state and generation: row fingerprints or
    /// run geometry depend on them, even when the history's content has not changed.
    var historicalConfiguration: Self {
        var copy = self
        copy.streamingText = ""
        copy.liveToolPhrase = nil
        copy.compactionNotice = nil
        copy.pendingRequestsVisible = false
        copy.pendingCount = 0
        copy.hasEarlierHistory = false
        copy.loadingEarlier = false
        copy.historyTotal = 0
        copy.earlierAnchorID = nil
        return copy
    }

    /// The expensive draft memo has a second, narrower key: the global measurement
    /// environment, plus exact local dependencies carried on each input. A change to one
    /// reaction, disclosure, card or selection still rebuilds the assembled row list and
    /// neighbour layout, but need not remeasure every other message.
    var draftConfiguration: Self {
        var copy = historicalConfiguration
        copy.reactions = [:]
        copy.cardStates = [:]
        copy.collapsedReasoning = []
        copy.expandedTools = []
        copy.expandedToolRuns = []
        copy.collapsedCommentary = []
        copy.expandedBodies = []
        copy.runningToolIDs = []
        copy.selectedSearchID = nil
        copy.readAloudEntryID = nil
        return copy
    }
}

/// Measurements depend on more than width. Invalidate when text settings, locale, calendar or
/// day change (a timestamp can acquire a date or a Yesterday prefix while the chat stays open).
struct ChatRowMeasurementEnvironment: Hashable {
    let textScale: CGFloat
    let dynamicType: String
    let contentSizeCategory: String
    let localeID: String
    let calendar: Calendar
    let dayStart: Date

    static func current(dynamicType: DynamicTypeSize = .large) -> Self {
        let calendar = Calendar.current
        return Self(textScale: TypeScale.factor,
                    dynamicType: String(describing: dynamicType),
                    contentSizeCategory: UITraitCollection.current.preferredContentSizeCategory.rawValue,
                    localeID: Locale.current.identifier,
                    calendar: calendar,
                    dayStart: calendar.startOfDay(for: Date()))
    }
}

/// A non-observable, one-entry memo owned by a conversation screen. Never mutate SwiftUI state
/// from body; only this private reference cache changes. Exact equality avoids hash collisions,
/// and retaining one projection bounds its lifetime and memory to the active screen.
final class ChatHistoricalRowCache {
    private struct Key: Equatable {
        let rows: [TranscriptRow]
        let config: ChatRowBuildConfiguration
    }

    /// Everything local to a transcript entry that a draft or its finish closure reads.
    /// Keep all entries of a grouped tool run, not just the run identity.
    private struct EntryDependencies: Equatable {
        let reaction: String?
        let selectedSearch: Bool
        let readAloud: Bool
        let running: Bool
        let collapsedReasoning: Bool
        let expandedTool: Bool
        let collapsedCommentary: Bool
        let expandedBody: Bool

        init(_ id: String, config: ChatRowBuildConfiguration) {
            reaction = config.reactions[id]
            selectedSearch = config.selectedSearchID == id
            readAloud = config.readAloudEntryID == id
            running = config.runningToolIDs.contains(id)
            collapsedReasoning = config.collapsedReasoning.contains(id)
            expandedTool = config.expandedTools.contains(id)
            collapsedCommentary = config.collapsedCommentary.contains(id)
            expandedBody = config.expandedBodies.contains(id)
        }
    }

    private enum RowDependencies: Equatable {
        case entry(EntryDependencies, cardStates: [String: CardLoader.State])
        case toolRun([EntryDependencies], expanded: Bool)
    }

    private typealias DraftInput = TranscriptRowProjectionInput<TranscriptRow, RowDependencies>
    private let memo = TranscriptProjectionMemo<Key, [ChatRowModel]>()
    private let draftMemo = TranscriptRowProjectionMemo<DraftInput, ChatRowBuildConfiguration, [ChatRowModelBuilder.Draft]>()

    /// A changed live row or one row's UI state invalidates the full projection, but leaves
    /// identical drafts reusable under the same global configuration. Never cache gaps or
    /// joined corners here: those depend on the adjacent row and are recomputed below.
    fileprivate func drafts(_ rows: [TranscriptRow], config: ChatRowBuildConfiguration,
                            build: (TranscriptRow) -> [ChatRowModelBuilder.Draft]) -> [ChatRowModelBuilder.Draft] {
        let cardIndex = TranscriptCardStateIndex(config.cardStates)
        let inputs = rows.map { row -> DraftInput in
            let dependencies: RowDependencies
            switch row {
            case .entry(let entry):
                dependencies = .entry(
                    EntryDependencies(entry.id, config: config),
                    cardStates: cardIndex.states(for: entry.id))
            case .toolRun(let run):
                dependencies = .toolRun(
                    run.entries.map { EntryDependencies($0.id, config: config) },
                    expanded: config.expandedToolRuns.contains(run.id))
            }
            return DraftInput(row: row, dependencies: dependencies)
        }
        let result = draftMemo.resolve(inputs, configuration: config.draftConfiguration) {
            build($0.row)
        }
        TranscriptBuildMeter.recordRowDraftProjection(hits: result.hits, misses: result.misses)
        return result.values.flatMap { $0 }
    }

    func rows(_ rows: [TranscriptRow], config: ChatRowBuildConfiguration,
              build: () -> [ChatRowModel]) -> [ChatRowModel] {
        let result = memo.resolve(Key(rows: rows, config: config.historicalConfiguration), build: build)
        TranscriptBuildMeter.recordHistoricalProjection(hit: result.hit, rows: result.value.count)
        return result.value
    }
}

/// Builds the complete, fixed-height row list newest-first for the flipped table.
enum ChatRowModelBuilder {
    static func build(transcriptRows: [TranscriptRow],
                      configuration config: ChatRowBuildConfiguration,
                      cache: ChatHistoricalRowCache? = nil) -> [ChatRowModel] {
        let historical = cache?.rows(transcriptRows, config: config) {
            buildHistorical(transcriptRows: transcriptRows, config: config, cache: cache)
        } ?? buildHistorical(transcriptRows: transcriptRows, config: config, cache: nil)
        return assemble(historical: historical, config: config)
    }

    private static func buildHistorical(transcriptRows: [TranscriptRow],
                                        config: ChatRowBuildConfiguration,
                                        cache: ChatHistoricalRowCache?) -> [ChatRowModel] {
        let drafts = cache?.drafts(transcriptRows, config: config) {
            makeDrafts(from: [$0], config: config)
        } ?? makeDrafts(from: transcriptRows, config: config)
        let placements = ChatRowBuilder.applyRunsAndGaps(drafts.map(\.member))
        var chronological: [ChatRowModel] = []
        chronological.reserveCapacity(drafts.count)
        for (index, draft) in drafts.enumerated() {
            let placement = index < placements.count
                ? placements[index]
                : ChatRunPlacement(continuesPrevious: false, continuesNext: false,
                                   gap: ChatLayout.turnGap, breakReason: .first)
            chronological.append(draft.finish(placement, config))
        }

        return Array(chronological.reversed())
    }

    /// Transient rows do not invalidate the historical measurements. Always construct them from
    /// the current configuration so streaming, approvals and paging remain live.
    private static func assemble(historical: [ChatRowModel],
                                 config: ChatRowBuildConfiguration) -> [ChatRowModel] {
        // Table row 0 is the newest row at the bottom of the flipped table.
        var display: [ChatRowModel] = []
        if config.isStreaming || !config.streamingText.isEmpty {
            display.append(makeStreamingRow(config: config))
        }
        if let notice = config.compactionNotice {
            display.append(makeFixedRow(
                id: "compaction-notice",
                kind: .compactionNotice(notice),
                fingerprint: notice,
                layoutFingerprint: notice,
                gap: 4,
                contentHeight: 34,
                anchorIDs: []))
        }
        if config.pendingRequestsVisible {
            let height = max(120, 116 + CGFloat(max(0, config.pendingCount - 1)) * 28)
            display.append(makeFixedRow(
                id: "pending-requests",
                kind: .pendingRequests,
                fingerprint: "\(config.pendingCount)|\(config.selectedSearchID ?? "")",
                layoutFingerprint: "pending|\(config.pendingCount)",
                gap: 4,
                contentHeight: height,
                anchorIDs: []))
        }
        display.append(contentsOf: historical)
        if config.hasEarlierHistory {
            display.append(makeFixedRow(
                id: "earlier-history",
                kind: .earlierHistory,
                fingerprint: "\(config.loadingEarlier)|\(config.historyTotal)",
                layoutFingerprint: "earlier|\(config.loadingEarlier)",
                gap: 8,
                contentHeight: 40,
                anchorIDs: []))
        }
        return display
    }

    // MARK: Drafts and run metadata

    fileprivate struct Draft {
        let id: String
        let kind: ChatRowKind
        let fingerprint: String
        let layoutFingerprint: String
        let anchorIDs: [String]
        let member: ChatRunMember
        let finish: (ChatRunPlacement, ChatRowBuildConfiguration) -> ChatRowModel
    }

    private static func makeDrafts(from rows: [TranscriptRow],
                                   config: ChatRowBuildConfiguration) -> [Draft] {
        var drafts: [Draft] = []
        for row in rows {
            switch row {
            case .toolRun(let run):
                let fp = run.entries.map { entryFingerprint($0, config: config) }.joined(separator: "~")
                let expanded = config.expandedToolRuns.contains(run.id)
                let memberExpansion = run.entries.map {
                    config.expandedTools.contains($0.id) ? "1" : "0"
                }.joined()
                let height = ToolCardLayout.runHeight(run: run,
                                                      expanded: expanded,
                                                      expandedTools: config.expandedTools,
                                                      rowWidth: config.rowWidth)
                let layout = "\(run.id)|\(expanded)|\(run.isRunning)|\(memberExpansion)|\(fp.hashValue)"
                let member = ChatRunMember(speaker: "tool", isMessage: false,
                                           at: run.entries.last?.at, breaksRun: true)
                drafts.append(Draft(
                    id: run.id,
                    kind: .toolRun(run),
                    fingerprint: fp + "|" + memberExpansion,
                    layoutFingerprint: layout,
                    anchorIDs: run.entries.map(\.id),
                    member: member,
                    finish: { placement, _ in
                        makeFixedRow(id: run.id, kind: .toolRun(run), fingerprint: fp + "|" + memberExpansion,
                                     layoutFingerprint: layout,
                                     gap: placement.gap, contentHeight: height,
                                     anchorIDs: run.entries.map(\.id))
                    }))
            case .entry(let entry):
                if entry.role == .user || entry.role == .assistant {
                    let botLabel = entry.botMessage != nil || BotMessageLabel.parse(entry.text) != nil
                    if botLabel {
                        let height = botMessageHeight(entry, width: config.rowWidth,
                                                      aliases: config.botProfileAliases,
                                                      recipient: config.botID)
                        let member = ChatRunMember(speaker: "bot-\(entry.role.rawValue)",
                                                   isMessage: false,
                                                   at: entry.at,
                                                   hasReaction: config.reactions[entry.id] != nil,
                                                   breaksRun: true)
                        drafts.append(Draft(
                            id: entry.id,
                            kind: .message(entry, isBotMessage: true),
                            fingerprint: entryFingerprint(entry, config: config),
                            layoutFingerprint: "\(entry.hashValue)|bot|\(config.rowWidth)",
                            anchorIDs: [entry.id],
                            member: member,
                            finish: { placement, cfg in
                                makeFixedRow(id: entry.id,
                                             kind: .message(entry, isBotMessage: true),
                                             fingerprint: entryFingerprint(entry, config: cfg),
                                             layoutFingerprint: "\(entry.hashValue)|bot|\(cfg.rowWidth)",
                                             gap: placement.gap,
                                             contentHeight: height,
                                             anchorIDs: [entry.id])
                            }))
                        continue
                    }

                    let cards = separateCardRefs(for: entry, config: config)
                    let reaction = config.reactions[entry.id]
                    let hasTimestamp = entry.at != nil && TranscriptVisibility.hasContent(entry)
                    let weight = makeMessageWeight(entry: entry,
                                                   config: config,
                                                   cards: cards,
                                                   reaction: reaction,
                                                   hasTimestamp: hasTimestamp)
                    let member = ChatRunMember(
                        speaker: entry.role.rawValue,
                        isMessage: true,
                        at: entry.at,
                        hasReaction: reaction != nil,
                        breaksRun: cards != nil || entry.presentation == .commentary
                            || !A2UIMarker.surfaces(in: entry.text).isEmpty
                            || GenUITag.boardID(in: entry.text) != nil)
                    let fp = entryFingerprint(entry, config: config)
                    let layoutFp = "\(entry.hashValue)|message|\(config.rowWidth)|\(reaction ?? "")|\(hasTimestamp)|\(config.collapsedCommentary.contains(entry.id))|\(config.expandedBodies.contains(entry.id))"
                    drafts.append(Draft(
                        id: entry.id,
                        kind: .message(entry, isBotMessage: false),
                        fingerprint: "\(fp)|message",
                        layoutFingerprint: layoutFp,
                        anchorIDs: [entry.id],
                        member: member,
                        finish: { placement, cfg in
                            makeBubbleRow(entry: entry,
                                          placement: placement,
                                          weight: weight,
                                          reaction: cfg.reactions[entry.id],
                                          hasTimestamp: hasTimestamp,
                                          config: cfg,
                                          fingerprint: "\(entryFingerprint(entry, config: cfg))|message",
                                          layoutFingerprint: layoutFp)
                        }))

                    if let cards {
                        for (index, ref) in cards.enumerated() {
                            let cardRowID = "card::\(entry.id)::\(index)::\(ref.id)"
                            let state = config.cardStates[cardRowID] ?? .idle
                            let cardHeight = ChatCardMetrics.height(for: state,
                                                                    width: max(1, config.rowWidth - ChatLayout.gutter * 2))
                            let card = Draft(
                                id: cardRowID,
                                kind: .card(entry, ref, index),
                                fingerprint: "\(fp)|card|\(ref.id)|\(index)|\(cardStateFingerprint(state))",
                                layoutFingerprint: "\(entry.hashValue)|card|\(ref.kind)|\(ref.file)|\(index)|\(cardHeight)",
                                anchorIDs: [],
                                member: ChatRunMember(speaker: entry.role.rawValue,
                                                      isMessage: false,
                                                      at: entry.at,
                                                      breaksRun: true),
                                finish: { placement, cfg in
                                    let state = cfg.cardStates[cardRowID] ?? .idle
                                    let height = ChatCardMetrics.height(for: state,
                                        width: max(1, cfg.rowWidth - ChatLayout.gutter * 2))
                                    return makeFixedRow(
                                        id: cardRowID,
                                        kind: .card(entry, ref, index),
                                        fingerprint: "\(entryFingerprint(entry, config: cfg))|card|\(ref.id)|\(index)|\(cardStateFingerprint(state))",
                                        layoutFingerprint: "\(entry.hashValue)|card|\(ref.kind)|\(ref.file)|\(index)|\(height)",
                                        gap: placement.gap,
                                        contentHeight: height,
                                        anchorIDs: [])
                                })
                            drafts.append(card)
                        }
                    }
                } else {
                    let height = auxiliaryHeight(entry, config: config)
                    let kind = rowKind(for: entry)
                    let layoutFp = "\(entry.hashValue)|\(entry.role.rawValue)|\(config.rowWidth)|\(auxiliaryStateKey(entry, config: config))"
                    let member = ChatRunMember(speaker: entry.role.rawValue,
                                               isMessage: false,
                                               at: entry.at,
                                               hasReaction: config.reactions[entry.id] != nil,
                                               breaksRun: true)
                    let fp = entryFingerprint(entry, config: config)
                    drafts.append(Draft(
                        id: entry.id,
                        kind: kind,
                        fingerprint: fp,
                        layoutFingerprint: layoutFp,
                        anchorIDs: [entry.id],
                        member: member,
                        finish: { placement, cfg in
                            makeFixedRow(
                                id: entry.id,
                                kind: rowKind(for: entry),
                                fingerprint: entryFingerprint(entry, config: cfg),
                                layoutFingerprint: layoutFp,
                                gap: placement.gap,
                                contentHeight: height,
                                anchorIDs: [entry.id])
                        }))
                }
            }
        }
        return drafts
    }

    private static func rowKind(for entry: TranscriptEntry) -> ChatRowKind {
        switch entry.role {
        case .reasoning: return .reasoning(entry)
        case .tool: return .tool(entry)
        case .system: return .system(entry)
        default: return .system(entry)
        }
    }

    // MARK: Heavy rows

    private struct MessageWeight {
        let contentHeight: CGFloat
        let contentWidth: CGFloat
        let hasAttachments: Bool
    }

    private static func makeMessageWeight(entry: TranscriptEntry,
                                          config: ChatRowBuildConfiguration,
                                          cards: [CardRef]?,
                                          reaction: String?,
                                          hasTimestamp: Bool) -> MessageWeight {
        let rowWidth = max(1, config.rowWidth)
        let isUser = entry.role == .user
        let attachmentHeight = attachmentBlockHeight(entry, config: config)
        let hasAttachments = attachmentHeight > 0
        let stampSize = hasTimestamp && entry.at != nil
            ? ChatRowTextMetrics.timestampSize(MessageTime.label(for: entry.at!))
            : nil
        let measured = ChatBubbleGeometry.fittingContentSize(
            rowWidth: rowWidth,
            isUser: isUser,
            timestampSize: stampSize,
            measure: { width in
                messageContentSize(entry: entry,
                                   config: config,
                                   cards: cards,
                                   isUser: isUser,
                                   width: width,
                                   attachmentHeight: attachmentHeight)
            })
        _ = reaction
        return MessageWeight(contentHeight: measured.height,
                             contentWidth: max(1, ceil(measured.width)),
                             hasAttachments: hasAttachments)
    }

    /// One content pass at the proposed bubble content width. The returned width is the widest
    /// rendered piece (the bubble's preferred width); the height is what that width wraps to.
    private static func messageContentSize(entry: TranscriptEntry,
                                           config: ChatRowBuildConfiguration,
                                           cards: [CardRef]?,
                                           isUser: Bool,
                                           width: CGFloat,
                                           attachmentHeight: CGFloat) -> ChatSize {
        let contentWidth = max(1, width)
        if entry.presentation == .commentary && config.collapsedCommentary.contains(entry.id) {
            return ChatSize(width: max(1, min(contentWidth, 210)), height: 20)
        }
        var height: CGFloat = 0
        var widest: CGFloat = 0
        let hasAttachments = attachmentHeight > 0
        if entry.presentation == .commentary {
            height += 24
            widest = min(contentWidth, 220)
        }

        if attachmentHeight > 0 {
            height += attachmentHeight
            let hasImages = entry.attachments.contains(where: \.isImage)
                || MessageRefs.attachments(in: entry.text).attachments.contains(where: { $0.kind == .image })
            widest = max(widest, min(contentWidth, hasImages ? 132 : 300))
        }
        let textHeight: CGFloat
        if isUser {
            let display = entry.displayText
            if display.isEmpty {
                textHeight = 0
            } else if TranscriptClamp.isLong(display) {
                if config.expandedBodies.contains(entry.id) {
                    let size = ChatRowTextMetrics.measurePlain(display, width: contentWidth)
                    textHeight = size.height
                    widest = max(widest, size.width)
                } else {
                    let preview = TranscriptClamp.preview(display)?.text ?? display
                    let size = ChatRowTextMetrics.measurePlain(preview, width: contentWidth)
                    textHeight = size.height + 30
                    widest = max(widest, size.width, 140)
                }
            } else {
                let size = ChatRowTextMetrics.measurePlain(display, width: contentWidth)
                textHeight = size.height
                widest = max(widest, size.width)
            }
        } else {
            var prose = assistantProseSize(entry, cards: cards, config: config, width: contentWidth)
            if isClampedLong(entry.text, cards: cards, config: config),
               !config.expandedBodies.contains(entry.id) {
                prose.height += 30
                prose.width = max(prose.width, 140)
            }
            textHeight = prose.height
            widest = max(widest, prose.width)
        }
        if textHeight > 0 {
            if hasAttachments { height += 6 }
            height += textHeight
        }
        if !isUser {
            let extra = assistantExtraHeight(entry, cards: cards, config: config, width: contentWidth)
            if extra > 0 { widest = max(widest, contentWidth) }
            height += extra
        }
        return ChatSize(width: max(1, ceil(min(contentWidth, max(widest, 1)))),
                        height: max(0, ceil(height)))
    }

    private static func makeBubbleRow(entry: TranscriptEntry,
                                      placement: ChatRunPlacement,
                                      weight: MessageWeight,
                                      reaction: String?,
                                      hasTimestamp: Bool,
                                      config: ChatRowBuildConfiguration,
                                      fingerprint: String,
                                      layoutFingerprint: String) -> ChatRowModel {
        let isUser = entry.role == .user
        let stampSize = hasTimestamp && entry.at != nil
            ? ChatRowTextMetrics.timestampSize(MessageTime.label(for: entry.at!))
            : nil
        let base = ChatRowBuilder.bubbleRow(
            id: entry.id,
            gap: placement.gap,
            rowWidth: config.rowWidth,
            isUser: isUser,
            contentSize: ChatSize(width: weight.contentWidth, height: weight.contentHeight),
            timestampSize: stampSize,
            continuesPrevious: placement.continuesPrevious,
            continuesNext: placement.continuesNext
        )
        let extraBelow: CGFloat = reaction == nil ? 0 : 24
        let layout: ChatRowLayout
        if extraBelow > 0 {
            layout = ChatRowLayout(
                id: base.id,
                gap: base.gap,
                contentHeight: base.contentHeight + extraBelow,
                height: base.height + extraBelow,
                bubble: base.bubble,
                bubbleOrigin: base.bubbleOrigin,
                contentFrame: base.contentFrame,
                timestampFrame: base.timestampFrame,
                bubbleFrame: base.bubbleFrame
            )
        } else {
            layout = base
        }
        return ChatRowModel(id: entry.id,
                            kind: .message(entry, isBotMessage: false),
                            fingerprint: fingerprint,
                            layoutFingerprint: layoutFingerprint,
                            layout: layout,
                            anchorIDs: [entry.id])
    }

    private static func assistantProseSize(_ entry: TranscriptEntry,
                                          cards: [CardRef]?,
                                          config: ChatRowBuildConfiguration,
                                          width: CGFloat) -> ChatSize {
        if entry.presentation == .commentary && config.collapsedCommentary.contains(entry.id) {
            return .zero
        }
        let text: String
        if let cards, config.cardsEnabled {
            let prose = WorkspaceLinkScan.scan(entry.text).prose
            let scan = CardMarker.scan(prose)
            text = scan.prose
        } else if config.a2uiEnabled, !A2UIMarker.surfaces(in: entry.text).isEmpty {
            text = A2UIMarker.textWithoutMarkers(WorkspaceLinkScan.scan(entry.text).prose)
        } else if let board = GenUITag.boardID(in: WorkspaceLinkScan.scan(entry.text).prose) {
            _ = board
            text = GenUITag.textWithoutTags(WorkspaceLinkScan.scan(entry.text).prose)
        } else {
            let scan = MessageRefs.replyAttachments(in: entry.text)
            text = scan.body
        }
        guard !text.isEmpty else { return .zero }
        if config.expandedBodies.contains(entry.id) {
            return ChatRowTextMetrics.measureMarkdown(text, width: width)
        }
        if TranscriptClamp.isLong(text) {
            let preview = TranscriptClamp.preview(text)?.text ?? text
            return ChatRowTextMetrics.measurePlain(preview, width: width)
        }
        return ChatRowTextMetrics.measureMarkdown(text, width: width)
    }

    private static func assistantExtraHeight(_ entry: TranscriptEntry,
                                             cards: [CardRef]?,
                                             config: ChatRowBuildConfiguration,
                                             width: CGFloat) -> CGFloat {
        var extra: CGFloat = 0
        if cards != nil, config.cardsEnabled {
            return 0
        }
        if config.a2uiEnabled {
            let surfaces = A2UIMarker.surfaces(in: entry.text)
            if !surfaces.isEmpty {
                extra += CGFloat(surfaces.count) * 180
            }
        } else if let board = GenUITag.boardID(in: WorkspaceLinkScan.scan(entry.text).prose) {
            _ = board
            extra += 260
        }
        let links = WorkspaceLinkScan.scan(entry.text).links.filter { !$0.location.kind.isImage }
        if !links.isEmpty { extra += CGFloat(links.count) * 56 }
        if entry.presentation == .commentary, config.collapsedCommentary.contains(entry.id) {
            extra = 0
        }
        return extra
    }

    private static func isClampedLong(_ text: String, cards: [CardRef]?, config: ChatRowBuildConfiguration) -> Bool {
        let prose: String
        if cards != nil, config.cardsEnabled {
            prose = CardMarker.scan(WorkspaceLinkScan.scan(text).prose).prose
        } else {
            prose = text
        }
        return !prose.isEmpty && TranscriptClamp.isLong(prose)
    }

    private static func attachmentBlockHeight(_ entry: TranscriptEntry,
                                              config: ChatRowBuildConfiguration) -> CGFloat {
        var images = 0
        var files = 0
        if !entry.attachments.isEmpty {
            images = entry.attachments.filter(\.isImage).count
            files = entry.attachments.filter { !$0.isImage }.count
        } else {
            let refs: [MessageAttachment]
            if entry.role == .user {
                refs = MessageRefs.attachments(in: entry.text).attachments
            } else if entry.role == .assistant || entry.role == .tool {
                let text = entry.role == .tool
                    ? entry.text + "\n" + (entry.tool?.detail ?? "")
                    : entry.text
                refs = MessageRefs.replyAttachments(in: text).attachments
            } else {
                refs = []
            }
            images = refs.filter { $0.kind == .image }.count
            files = refs.count - images
        }
        guard images + files > 0 else { return 0 }
        var height: CGFloat = 0
        if images > 0 {
            height += CGFloat(images) * 132 + CGFloat(max(0, images - 1)) * 4
        }
        if files > 0 {
            if height > 0 { height += 6 }
            height += CGFloat(files) * 54 + CGFloat(max(0, files - 1)) * 5
        }
        return height
    }

    private static func botMessageHeight(_ entry: TranscriptEntry, width: CGFloat,
                                         aliases: [String: String], recipient: String) -> CGFloat {
        let label = BotMessageLabel.presentation(for: entry, aliases: aliases, recipient: recipient)
        let body = label?.body ?? entry.text
        let textHeight = ChatRowTextMetrics.measureMarkdown(body,
                                                         width: max(1, width - ChatLayout.gutter * 2 - 28)).height
        var height = 54 + textHeight
        if let reply = label?.reply, !reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            height += 8 + ChatRowTextMetrics.measureMarkdown(
                reply, width: max(1, width - ChatLayout.gutter * 2 - 28)).height
        }
        return max(72, ceil(height))
    }

    private static func auxiliaryHeight(_ entry: TranscriptEntry,
                                        config: ChatRowBuildConfiguration) -> CGFloat {
        let width = max(1, config.rowWidth - ChatLayout.gutter * 2)
        switch entry.role {
        case .reasoning:
            if config.collapsedReasoning.contains(entry.id) { return 24 }
            let text = entry.text
            let measured = ChatRowTextMetrics.measure(
                text: text,
                font: ChatRowTextMetrics.reasoningFont,
                width: width,
                lineSpacing: 3,
                color: UIColor(Tokens.textMuted)).height
            return max(24, measured + 34)
        case .tool:
            let output = entry.tool?.detail ?? ""
            if config.expandedTools.contains(entry.id) && !output.isEmpty {
                let outputHeight = ChatRowTextMetrics.measure(
                    text: output,
                    font: ChatRowTextMetrics.monoFont,
                    width: max(1, width - 40),
                    lineSpacing: 5).height
                return min(280, outputHeight + 74)
            }
            return 40
        case .system:
            let measured = ChatRowTextMetrics.measure(
                text: entry.text,
                font: ChatRowTextMetrics.smallFont,
                width: max(1, width - 24),
                lineSpacing: 0).height
            return ceil(measured + 8)
        default:
            return 36
        }
    }

    private static func auxiliaryStateKey(_ entry: TranscriptEntry,
                                          config: ChatRowBuildConfiguration) -> String {
        switch entry.role {
        case .reasoning: return config.collapsedReasoning.contains(entry.id) ? "c" : "e"
        case .tool: return config.expandedTools.contains(entry.id) ? "e" : "c"
        default: return ""
        }
    }

    /// Exact inner-card target helper: the builder and the card view share `ToolCardLayout`, so
    /// search targets the same rects the table is laid out with.
    static func memberCenterOffset(run: ToolRun, entryID: String, width: CGFloat) -> CGFloat? {
        ToolCardLayout.memberCenterOffset(run: run, entryID: entryID,
                                          expandedTools: [], rowWidth: width)
    }

    static func memberCenterOffset(run: ToolRun, entryID: String,
                                   expandedTools: Set<String>, rowWidth: CGFloat) -> CGFloat? {
        ToolCardLayout.memberCenterOffset(run: run, entryID: entryID,
                                          expandedTools: expandedTools, rowWidth: rowWidth)
    }

    // MARK: Card splitting and measurements

    static func separateCardRefs(for entry: TranscriptEntry,
                                 config: ChatRowBuildConfiguration) -> [CardRef]? {
        guard entry.role == .assistant,
              entry.botMessage == nil,
              config.cardsEnabled,
              config.selectedSessionID != nil else { return nil }
        let prose = WorkspaceLinkScan.scan(entry.text).prose
        let scan = CardMarker.scan(prose)
        guard !scan.refs.isEmpty else { return nil }
        if config.a2uiEnabled && !A2UIMarker.surfaces(in: entry.text).isEmpty { return nil }
        guard GenUITag.boardID(in: prose) == nil else { return nil }
        return scan.refs
    }

    private static func cardStateFingerprint(_ state: CardLoader.State) -> String {
        switch state {
        case .idle: return "idle"
        case .loading: return "loading"
        case .unavailable: return "unavailable"
        case .loaded(let model): return "loaded|\(String(describing: model).hashValue)"
        }
    }

    static func entryFingerprint(_ entry: TranscriptEntry,
                                 config: ChatRowBuildConfiguration) -> String {
        let reaction = config.reactions[entry.id] ?? ""
        return "\(entry.hashValue)|\(reaction)|\(config.selectedSearchID == entry.id)|\(config.readAloudEntryID == entry.id)|\(config.isStreaming)|\(config.runningToolIDs.contains(entry.id))|\(config.transcriptGeneration)"
    }

    // MARK: Fixed helpers

    private static func makeStreamingRow(config: ChatRowBuildConfiguration) -> ChatRowModel {
        let width = max(1, config.rowWidth - ChatLayout.gutter * 2)
        let textHeight = config.streamingText.isEmpty
            ? 0
            : ChatRowTextMetrics.measureMarkdown(config.streamingText, width: width).height
        // The status row scales with Dynamic Type (avatar + line height + 4 pt row padding),
        // matching `WorkingStatus`; the old fixed 26 pt clipped large text. It still never
        // changes height on every tick of the phrase.
        let statusHeight = max(26, ceil(max(WorkingStatus.avatarSide, WorkingStatus.lineHeight) + 4))
        let height = statusHeight + (textHeight > 0 ? 8 + textHeight + 8 : 0)
        let fp = "\(config.streamingText.hashValue)|\(config.streamingText.count)|\(config.liveToolPhrase ?? "")|\(config.selectedSearchID == Self.streamingSearchID)|\(statusHeight)"
        return makeFixedRow(
            id: Self.streamingSearchID,
            kind: .streaming,
            fingerprint: fp,
            layoutFingerprint: "stream|\(config.rowWidth)|\(config.streamingText.hashValue)|\(config.liveToolPhrase ?? "")|\(statusHeight)",
            gap: 8,
            contentHeight: ceil(max(44, height)),
            anchorIDs: [Self.streamingSearchID])
    }

    static let streamingSearchID = "conversation-streaming-search"

    private static func makeFixedRow(id: String,
                                     kind: ChatRowKind,
                                     fingerprint: String,
                                     layoutFingerprint: String,
                                     gap: CGFloat,
                                     contentHeight: CGFloat,
                                     anchorIDs: [String]) -> ChatRowModel {
        let layout = ChatRowLayout.fixed(id: id, gap: gap, contentHeight: contentHeight)
        return ChatRowModel(id: id, kind: kind, fingerprint: fingerprint,
                            layoutFingerprint: layoutFingerprint,
                            layout: layout, anchorIDs: anchorIDs)
    }
}

/// Deterministic card heights from the decoded card model and the same text metrics as prose.
enum ChatCardMetrics {
    private struct MeasuredCard {
        let card: Card
        let width: CGFloat
        let height: CGFloat
    }

    @MainActor private static var measuredCards: [MeasuredCard] = []

    /// Approval/task key-value rows wrap independently, and their controls share one HStack.
    /// Measure the real renderer rather than guessing a fixed height per fact or button row.
    /// Historical projection runs on the main thread; cache by the entire immutable card and
    /// exact column width so scrolling does not repeatedly construct hosting controllers.
    private static func renderedHeight(for card: Card, width: CGFloat) -> CGFloat {
        MainActor.assumeIsolated {
            let width = max(1, min(width, CardMeasure.column))
            if let cached = measuredCards.first(where: { $0.card == card && $0.width == width }) {
                return cached.height
            }
            // No action handler: measuring can never send an approval or start a turn.
            let host = UIHostingController(rootView:
                CardView(model: .available(card))
                    .fixedSize(horizontal: false, vertical: true))
            let size = host.sizeThatFits(in: CGSize(width: width, height: .greatestFiniteMagnitude))
            let height = ceil(size.height)
            if measuredCards.count >= 128 { measuredCards.removeFirst() }
            measuredCards.append(MeasuredCard(card: card, width: width, height: height))
            return height
        }
    }

    static func height(for state: CardLoader.State, width: CGFloat) -> CGFloat {
        switch state {
        case .idle, .loading:
            // A zero-height EmptyView can never mount the row's fetch task in the table.
            // Reserve the same visible loading control the row actually renders.
            return 48
        case .unavailable:
            let message = CardModel.unavailableMessage
            let textHeight = ChatRowTextMetrics.measure(
                text: message,
                font: UIFont.systemFont(ofSize: 12),
                width: max(1, width - 24)).height
            return ceil(textHeight + 22 + 4 + 50) // visible Retry control and spacing
        case .loaded(let model):
            return height(for: model, width: width) + 4
        }
    }

    static func height(for model: CardModel, width: CGFloat) -> CGFloat {
        switch model {
        case .unavailable(let message):
            let textHeight = ChatRowTextMetrics.measure(
                text: message,
                font: UIFont.systemFont(ofSize: 12),
                width: max(1, width - 24)).height
            return ceil(textHeight + 22)
        case .available(let card):
            return height(for: card, width: width)
        }
    }

    static func height(for card: Card, width: CGFloat) -> CGFloat {
        if card.kind == .approval || card.kind == .task {
            return renderedHeight(for: card, width: width)
        }
        let inner = max(1, width - 28)
        let heading = ChatRowTextMetrics.measure(
            text: card.heading,
            font: UIFont.systemFont(ofSize: 15, weight: .semibold),
            width: inner,
            lineSpacing: 2).height
        var total = 28 + heading
        if let lead = card.leadText {
            total += 10 + ChatRowTextMetrics.measure(
                text: lead,
                font: UIFont.systemFont(ofSize: 13.5),
                width: inner,
                lineSpacing: 3).height
        } else {
            for block in card.body {
                switch block {
                case .text(let text):
                    total += 10 + ChatRowTextMetrics.measure(
                        text: text,
                        font: UIFont.systemFont(ofSize: 13),
                        width: inner,
                        lineSpacing: 3).height
                case .kv(let rows), .fields(let rows):
                    total += 10 + CGFloat(rows.count) * 26
                }
            }
        }
        if let email = card.email {
            total += 10
            if let to = email.to, !to.isEmpty { total += 34 }
            if let cc = email.cc, !cc.isEmpty { total += 34 }
            if let subject = email.subject, !subject.isEmpty { total += 34 }
            if let body = email.bodyText, !body.isEmpty {
                total += 60 + ChatRowTextMetrics.measure(
                    text: body,
                    font: UIFont.systemFont(ofSize: 13),
                    width: inner).height
            }
        }
        if card.kind == .infographic {
            total += 180
            total += CGFloat(card.infographic?.facts.count ?? 0) * 26
        }
        if card.kind == .blocks {
            total += CGFloat(card.blocks?.blocks.count ?? 0) * 96
        }
        if card.resolvedLabel != nil { total += 28 }
        if !card.actions.isEmpty && !card.isResolved {
            total += 10 + CGFloat((card.actions.count + 1) / 2) * 46
        }
        return ceil(total)
    }
}


/// One exact geometry contract for grouped tool cards: the renderer, the premeasuring row model
/// and Find all read these numbers. The header is measured as its real single line (not the raw
/// multiline entry text), only an expanded card with output reserves a body, and there is no
/// trailing inter-card gap after the final member.
enum ToolCardLayout {
    /// The body viewport cap (the output scrolls past it rather than growing without bound).
    static let bodyLimit: CGFloat = 280
    /// 10 pt inner + 10 pt outer vertical padding around `ToolBodyView`.
    static let bodyChromeHeight: CGFloat = 40
    static let bodyHairlineHeight: CGFloat = 1
    /// `VStack(alignment: .leading, spacing: 8)` between the group header and its cards.
    static let interCardGap: CGFloat = 8

    static func cardWidth(rowWidth: CGFloat) -> CGFloat {
        max(1, rowWidth - ChatLayout.gutter * 2 - 2)
    }

    /// The run's summary header (chevron + one line, 6 pt vertical padding).
    static func groupHeaderHeight() -> CGFloat {
        max(9, ceil(ChatRowTextMetrics.smallFont.lineHeight)) + 12
    }

    /// A member card's header: one-line monospaced name/summary, 8 pt vertical padding, 14 pt icon.
    static func headerHeight() -> CGFloat {
        max(14, ceil(ChatRowTextMetrics.monoFont.lineHeight)) + 16
    }

    static func name(for entry: TranscriptEntry) -> String {
        let parsed = MobileToolRow.parse(entry.text).name
        if let explicit = entry.tool?.name, !explicit.isEmpty { return explicit }
        return parsed
    }

    static func summary(for entry: TranscriptEntry) -> String? {
        ToolPayload.headline(raw: entry.tool?.args)
            ?? ToolPayload.headline(raw: entry.tool?.context)
            ?? MobileToolRow.parse(entry.text).summary
    }

    static func output(for entry: TranscriptEntry) -> String? {
        guard let detail = entry.tool?.detail,
              !detail.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return ToolPayload.info(raw: detail)?.body ?? detail
    }

    /// The visible text height of an expanded body at the exact width it renders in.
    static func bodyContentHeight(output: String, cardWidth: CGFloat) -> CGFloat {
        let textWidth = max(1, cardWidth - 40)
        if let numbered = ToolBodyView.numberedLines(output), !numbered.isEmpty {
            let gutterAndGap: CGFloat = 32
            let lineWidth = max(1, textWidth - gutterAndGap)
            var height: CGFloat = 0
            for (index, line) in numbered.enumerated() {
                let value = line.text.isEmpty ? " " : line.text
                height += max(1, ceil(ChatRowTextMetrics.measure(text: value,
                                                                 font: ChatRowTextMetrics.monoFont,
                                                                 width: lineWidth).height))
                if index < numbered.count - 1 { height += 1 }
            }
            return ceil(height)
        }
        return ceil(ChatRowTextMetrics.measure(text: output,
                                               font: ChatRowTextMetrics.monoFont,
                                               width: textWidth).height)
    }

    static func cardHeight(entry: TranscriptEntry, expanded: Bool, cardWidth: CGFloat) -> CGFloat {
        let header = headerHeight()
        guard expanded, let output = output(for: entry) else { return header }
        let visible = min(bodyLimit, bodyContentHeight(output: output, cardWidth: cardWidth))
        return header + bodyHairlineHeight + bodyChromeHeight + visible
    }

    static func runHeight(run: ToolRun, expanded: Bool, expandedTools: Set<String>,
                          rowWidth: CGFloat) -> CGFloat {
        let header = groupHeaderHeight()
        guard expanded, !run.entries.isEmpty else { return header }
        let width = cardWidth(rowWidth: rowWidth)
        let cards = run.entries.reduce(CGFloat.zero) { total, entry in
            total + cardHeight(entry: entry, expanded: expandedTools.contains(entry.id), cardWidth: width)
        }
        let gaps = interCardGap + CGFloat(max(0, run.entries.count - 1)) * interCardGap
        return ceil(header + gaps + cards)
    }

    static func memberCenterOffset(run: ToolRun, entryID: String,
                                   expandedTools: Set<String>, rowWidth: CGFloat) -> CGFloat? {
        guard let index = run.entries.firstIndex(where: { $0.id == entryID }) else { return nil }
        let width = cardWidth(rowWidth: rowWidth)
        var cursor = groupHeaderHeight() + interCardGap
        for (position, entry) in run.entries.enumerated() {
            let height = cardHeight(entry: entry, expanded: expandedTools.contains(entry.id), cardWidth: width)
            if position == index { return cursor + height / 2 }
            cursor += height + interCardGap
        }
        return nil
    }
}
