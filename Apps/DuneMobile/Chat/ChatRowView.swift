import SwiftUI
import AVFoundation
import UIKit
import DuneKit
import DuneAppKit
import DuneRender
import DuneUI
import DuneA2UI
import DuneCards

/// A single premeasured transcript cell. The bubble, its text, its attachments and its timestamp
/// are placed from the row model's geometry; nothing in this view reports a height back.
struct ChatRowView: View {
    let row: ChatRowModel
    let rowWidth: CGFloat
    let botID: String
    let botTint: Color
    @ObservedObject var expansions: ChatExpansionStore
    var reaction: String? = nil
    var onReact: (String) -> Void = { _ in }
    var canReact: Bool = false
    var turnRunning: Bool = false
    var streamingText: String = ""
    var runningToolIDs: Set<String> = []
    var liveToolPhrase: String? = nil
    var liveToolToken: String? = nil
    var readAloudIsActive: Bool = false
    var onReadAloud: (String) -> Void = { _ in }
    var onStopReadAloud: () -> Void = {}
    var onEditAndResend: ((TranscriptEntry) -> Void)? = nil
    var onDelete: ((TranscriptEntry) -> Void)? = nil
    var onExpandApproval: () -> Void = {}
    var onOpenToolDetails: (TranscriptEntry) -> Void = { _ in }
    var onCardState: (String, CardLoader.State) -> Void = { _, _ in }

    var body: some View {
        Group {
            switch row.kind {
            case .message(let entry, let isBotMessage):
                if isBotMessage {
                    botMessage(entry)
                        .padding(.horizontal, Geometry.chatGutter)
                        .padding(.top, row.layout.gap)
                } else {
                    bubbleMessage(entry)
                }
            case .card(let entry, let ref, _):
                cardRow(entry: entry, ref: ref)
            case .reasoning(let entry):
                reasoningRow(entry)
            case .tool(let entry):
                toolRow(entry)
            case .toolRun(let run):
                toolRunRow(run)
            case .system(let entry):
                systemRow(entry)
            case .streaming:
                streamingRow
            case .compactionNotice(let notice):
                HStack(spacing: 6) {
                    Image(systemName: "arrow.triangle.2.circlepath")
                    Text(notice)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textSecondary)
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.top, row.layout.gap)
                .accessibilityIdentifier("compactionNotice")
            case .pendingRequests:
                pendingRequestsRow
            case .earlierHistory:
                EarlierHistoryRow(isLoading: app.model.loadingEarlier,
                                  total: app.model.historyTotal) {
                    Task { await app.model.loadEarlierHistory() }
                }
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.top, row.layout.gap)
            }
        }
        .frame(width: rowWidth, height: row.height, alignment: .topLeading)
        .clipped()
    }

    @EnvironmentObject private var app: AppEnvironment

    // MARK: Bubble messages

    private func bubbleMessage(_ entry: TranscriptEntry) -> some View {
        let layout = row.layout
        let bubble = layout.bubble
        let bubbleFrame = layout.bubbleFrame ?? .zero
        let contentFrame = layout.contentFrame ?? .zero
        let stampFrame = layout.timestampFrame
        let corners = bubble?.corners ?? ChatBubbleCorners(uniform: ChatLayout.bubbleRadius)
        let isUser = entry.role == .user
        let fill = isUser ? botTint.opacity(0.16) : Tokens.surface.opacity(0.78)
        let stroke = isUser ? botTint.opacity(0.45) : Tokens.border.opacity(0.45)

        return ZStack(alignment: .topLeading) {
            ZStack(alignment: .topLeading) {
                unevenRounded(corners)
                    .fill(fill)
                    .overlay(unevenRounded(corners).strokeBorder(stroke, lineWidth: isUser ? 1 : 0.75))
                    .frame(width: bubbleFrame.width, height: bubbleFrame.height)

                bubbleContent(entry)
                    .frame(width: contentFrame.width, height: contentFrame.height,
                           alignment: .topLeading)
                    .clipped()
                    .offset(x: contentFrame.x - bubbleFrame.x,
                            y: contentFrame.y - bubbleFrame.y)

                if let stampFrame, let at = entry.at, TranscriptVisibility.hasContent(entry) {
                    Text(MessageTime.label(for: at))
                        .font(.system(size: 10, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(1)
                        .fixedSize(horizontal: true, vertical: true)
                        .accessibilityLabel("Sent \(MessageTime.label(for: at))")
                        .frame(width: stampFrame.width, height: stampFrame.height,
                               alignment: .trailing)
                        .offset(x: stampFrame.x - bubbleFrame.x,
                                y: stampFrame.y - bubbleFrame.y)
                        .allowsHitTesting(false)
                }
            }
            .frame(width: bubbleFrame.width, height: bubbleFrame.height, alignment: .topLeading)
            .contentShape(Rectangle())
            .offset(x: bubbleFrame.x, y: bubbleFrame.y)
            .simultaneousGesture(
                LongPressGesture(minimumDuration: 0.35)
                    .onEnded { _ in raiseActions(entry) }
            )

            if let reaction {
                Button {
                    onReact(reaction)
                    Haptics.selection()
                } label: {
                    Text(reaction)
                        .font(.system(size: 13))
                        .padding(.horizontal, 7)
                        .padding(.vertical, 2)
                        .background(Tokens.surfaceRaised, in: Capsule())
                        .overlay(Capsule().strokeBorder(Tokens.border.opacity(0.6), lineWidth: 0.5))
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Remove your \(ReactionEmoji.name(reaction)) reaction")
                .duneFocusQuiet()
                .offset(x: isUser
                        ? max(Geometry.chatGutter, bubbleFrame.maxX - 34)
                        : bubbleFrame.minX + 4,
                        y: bubbleFrame.maxY + 1)
            }
        }
        .frame(width: rowWidth, height: row.height, alignment: .topLeading)
    }

    private func unevenRounded(_ corners: ChatBubbleCorners) -> UnevenRoundedRectangle {
        UnevenRoundedRectangle(
            topLeadingRadius: corners.topLeading,
            bottomLeadingRadius: corners.bottomLeading,
            bottomTrailingRadius: corners.bottomTrailing,
            topTrailingRadius: corners.topTrailing,
            style: .continuous
        )
    }

    @ViewBuilder
    private func bubbleContent(_ entry: TranscriptEntry) -> some View {
        if entry.role == .user {
            userContent(entry)
        } else if entry.presentation == .commentary {
            commentaryContent(entry)
        } else {
            assistantContent(entry)
        }
    }

    @ViewBuilder
    private func commentaryContent(_ entry: TranscriptEntry) -> some View {
        let collapsed = expansions.collapsedCommentary.contains(entry.id)
        VStack(alignment: .leading, spacing: 4) {
            Button {
                Haptics.selection()
                expansions.toggleCommentary(entry.id)
            } label: {
                HStack(spacing: 5) {
                    Image(systemName: "text.alignleft")
                    Text("Working notes · \(entry.commentaryUpdateCount) updates")
                    Image(systemName: collapsed ? "chevron.right" : "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                    Spacer(minLength: 0)
                }
                .font(TypeScale.font(TypeScale.sm))
                .foregroundStyle(Tokens.textTertiary)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .duneFocusQuiet()
            if !collapsed {
                assistantContent(entry)
            }
        }
    }

    // MARK: User content

    @State private var resolvedAttachments: [MessageAttachment] = []
    @State private var replyScan: MessageAttachmentScan?
    @State private var viewingImage: ViewedGallery?
    @State private var showingSelection = false
    @State private var showingActions = false
    @State private var opensAbove = false
    @State private var rowFrame: CGRect = .zero
    @State private var rowSize: CGSize = .zero
    @State private var pairPeer: String?
    @State private var markdownCache = RowMarkdownCache()
    @State private var cardStates: [String: CardLoader.State] = [:]
    @StateObject private var attachments = AttachmentOpenCoordinator()

    struct ViewedGallery: Identifiable {
        let id = UUID()
        let items: [ImageViewer.Item]
        let startIndex: Int
    }

    @ViewBuilder
    private func userContent(_ entry: TranscriptEntry) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if !entry.attachments.isEmpty {
                sentAttachments(entry)
            } else if !resolvedAttachments.isEmpty {
                ReferenceAttachmentsView(
                    attachments: resolvedAttachments,
                    profile: attachmentProfile,
                    cachedBytes: { reference in
                        AttachmentByteCache.data(for: reference.cacheKey(profile: attachmentProfile))
                    },
                    load: loadReference,
                    onOpenImage: showPicture,
                    onOpenFile: showFile)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            if !entry.displayText.isEmpty {
                ChatClampedText(text: entry.displayText,
                                messageID: entry.id,
                                isUser: true,
                                expansions: expansions)
            }
        }
        .task(id: entry.id) { await resolveReferencedAttachments(entry) }
        .background(rowFrameReader)
        .onPreferenceChange(ChatRowFrameKey.self) { rowFrame = $0 }
        .popover(isPresented: $showingActions,
                 attachmentAnchor: .point(UnitPoint(x: 0.5, y: visibleAnchorY())),
                 arrowEdge: opensAbove ? .bottom : .top) {
            actionCard(entry)
                .presentationCompactAdaptation(.popover)
        }
        .fullScreenCover(item: $viewingImage) { gallery in
            ImageViewer(items: gallery.items, startIndex: gallery.startIndex, canExport: false) {
                viewingImage = nil
            }
            .preferredColorScheme(.dark)
            .duneSheetChrome()
        }
        .sheet(isPresented: $showingSelection) {
            selectionSheet(entry)
                .duneSheetChrome()
        }
        .onAppear(perform: wireAttachmentOpener)
    }

    // MARK: Assistant content

    @ViewBuilder
    private func assistantContent(_ entry: TranscriptEntry) -> some View {
        let files = replyScan.map { scan in
            WorkspaceLinkScan(prose: scan.body, links: WorkspaceLinkScan.scan(entry.text).links)
        } ?? WorkspaceLinkScan.scan(entry.text)
        let cardsActive = CardsSettings.isEnabled
            && !(app.model.selectedSessionID ?? "").isEmpty
        let cardScan = CardMarker.scan(WorkspaceLinkScan.scan(entry.text).prose)
        let surfaces = A2UISurfaceSettings.isEnabled ? A2UIMarker.surfaces(in: entry.text) : []

        VStack(alignment: .leading, spacing: 2) {
            if A2UISurfaceSettings.isEnabled, !surfaces.isEmpty {
                let prose = A2UIMarker.textWithoutMarkers(files.prose)
                if !prose.isEmpty {
                    ChatClampedText(text: prose, messageID: entry.id,
                                    isUser: false, expansions: expansions)
                }
                ForEach(Array(surfaces.enumerated()), id: \.offset) { _, payload in
                    A2UISurfaceView(payload: payload)
                        .cardColumn()
                        .padding(.vertical, 2)
                }
            } else if cardsActive, !cardScan.refs.isEmpty {
                let prose = cardScan.prose
                if !prose.isEmpty {
                    ChatClampedText(text: prose, messageID: entry.id,
                                    isUser: false, expansions: expansions)
                }
            } else if let boardID = GenUITag.boardID(in: files.prose) {
                let prose = GenUITag.textWithoutTags(files.prose)
                if !prose.isEmpty {
                    ChatClampedText(text: prose, messageID: entry.id,
                                    isUser: false, expansions: expansions)
                }
                GenUICard(blockID: boardID)
                    .cardColumn()
                    .padding(.vertical, 2)
            } else {
                let prose = files.prose
                if !prose.isEmpty {
                    ChatClampedText(text: prose, messageID: entry.id,
                                    isUser: false, expansions: expansions)
                }
            }

            if !resolvedAttachments.isEmpty {
                ReferenceAttachmentsView(
                    attachments: resolvedAttachments,
                    profile: attachmentProfile,
                    cachedBytes: { reference in
                        AttachmentByteCache.data(for: reference.cacheKey(profile: attachmentProfile))
                    },
                    load: loadReference,
                    onOpenImage: showPicture,
                    onOpenFile: showFile)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            replyFileRows(files.links)
        }
        .task(id: entry.id) { await resolveReferencedAttachments(entry) }
        .background(rowFrameReader)
        .onPreferenceChange(ChatRowFrameKey.self) { rowFrame = $0 }
        .popover(isPresented: $showingActions,
                 attachmentAnchor: .point(UnitPoint(x: 0.5, y: visibleAnchorY())),
                 arrowEdge: opensAbove ? .bottom : .top) {
            actionCard(entry)
                .presentationCompactAdaptation(.popover)
        }
        .fullScreenCover(item: $viewingImage) { gallery in
            ImageViewer(items: gallery.items, startIndex: gallery.startIndex, canExport: false) {
                viewingImage = nil
            }
            .preferredColorScheme(.dark)
            .duneSheetChrome()
        }
        .sheet(isPresented: $showingSelection) {
            selectionSheet(entry)
                .duneSheetChrome()
        }
        .onAppear(perform: wireAttachmentOpener)
    }

    private var rowFrameReader: some View {
        GeometryReader { geo in
            Color.clear
                .preference(key: ChatRowFrameKey.self, value: geo.frame(in: .global))
                .onAppear { rowSize = geo.size }
                .onChange(of: geo.size) { _, size in rowSize = size }
        }
    }

    @ViewBuilder
    private func selectionSheet(_ entry: TranscriptEntry) -> some View {
        NavigationStack {
            ScrollView {
                MobileSelectableText(attributed: MobileProse.plain(entry.text), allowsSelection: true)
                    .padding()
            }
            .navigationTitle("Select Text")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { showingSelection = false }.duneFocusQuiet()
                }
            }
        }
        .duneSheetChrome()
    }

    // MARK: Attachments

    private var attachmentProfile: String {
        botID.isEmpty ? (app.model.selectedBotID ?? "") : botID
    }

    private func resolveReferencedAttachments(_ entry: TranscriptEntry) async {
        guard entry.attachments.isEmpty else { return }
        let text = entry.role == .tool ? entry.text + "\n" + (entry.tool?.detail ?? "") : entry.text
        let role = entry.role
        let parsed = await Task.detached(priority: .userInitiated) { () -> MessageAttachmentScan? in
            switch role {
            case .user:
                let references = MessageRefs.attachments(in: entry.text).attachments
                return references.isEmpty ? nil : MessageAttachmentScan(body: entry.text,
                                                                        attachments: references)
            case .assistant, .tool:
                let scan = MessageRefs.replyAttachments(in: text)
                return scan.attachments.isEmpty ? nil : scan
            case .system, .reasoning:
                return nil
            }
        }.value
        guard let parsed else { return }
        replyScan = parsed
        resolvedAttachments = parsed.attachments
    }

    private func loadReference(_ reference: MessageAttachment) async throws -> Data {
        let model = app.model
        let profile = attachmentProfile
        return try await AttachmentReferenceReader.bytes(for: reference, profile: profile) { location in
            try await model.attachmentFile(for: location)
        }
    }

    private func showPicture(_ reference: MessageAttachment, data: Data) {
        viewingImage = ViewedGallery(items: [ImageViewer.Item(data: data, name: reference.name)],
                                     startIndex: 0)
    }

    private func showFile(_: MessageAttachment, url: URL) {
        MobileAttachmentShare.present(url)
    }

    private func wireAttachmentOpener() {
        let model = app.model
        attachments.loader = { location in try await model.attachmentFile(for: location) }
        attachments.present = { url in MobileAttachmentShare.present(url) }
    }

    @ViewBuilder
    private func sentAttachments(_ entry: TranscriptEntry) -> some View {
        let bubbleAttachments = entry.attachments
        VStack(alignment: .trailing, spacing: 4) {
            ForEach(bubbleAttachments.filter { $0.isImage }) { attachment in
                if let data = attachment.imageData {
                    Button { openImage(attachment, all: bubbleAttachments) } label: {
                        AttachmentThumbnail(data: data, size: 132)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(Tokens.borderStrong, lineWidth: 1)
                            )
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Attached image \(attachment.name)")
                    .duneFocusQuiet()
                } else {
                    attachmentChip(attachment.name)
                }
            }
            ForEach(bubbleAttachments.filter { !$0.isImage }) { attachment in
                sentFileRow(attachment)
            }
        }
    }

    private func openImage(_ attachment: SentAttachment, all: [SentAttachment]) {
        let pictures = all.filter(\.isImage).compactMap { item -> (SentAttachment, Data)? in
            guard let data = item.imageData else { return nil }
            return (item, data)
        }
        let start = pictures.firstIndex { $0.0.id == attachment.id } ?? 0
        viewingImage = ViewedGallery(
            items: pictures.map { ImageViewer.Item(data: $0.1, name: $0.0.name) },
            startIndex: start)
    }

    private func attachmentChip(_ name: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: "doc").font(.system(size: 10))
            Text(name).font(TypeScale.font(TypeScale.sm)).lineLimit(1)
        }
        .foregroundStyle(Tokens.textSecondary)
        .padding(.horizontal, 9)
        .padding(.vertical, 5)
        .background(Tokens.surface, in: Capsule())
    }

    @ViewBuilder
    private func sentFileRow(_ attachment: SentAttachment) -> some View {
        let profile = botID.isEmpty ? (app.model.selectedBotID ?? "") : botID
        let location = AttachmentLocation.uploaded(profile: profile, name: attachment.name)
        let coordinator = attachments
        AttachmentFileRow(name: attachment.name,
                          kind: location.kind,
                          size: attachment.size ?? AttachmentFileCache.cachedSize(for: location),
                          status: coordinator.status(for: location),
                          onOpen: { coordinator.open(location) },
                          onRetry: { coordinator.open(location) })
            .frame(maxWidth: 300)
    }

    @ViewBuilder
    private func replyFileRows(_ links: [WorkspaceFileLink]) -> some View {
        let files = links.filter { !$0.location.kind.isImage }
        if !files.isEmpty {
            let coordinator = attachments
            VStack(alignment: .leading, spacing: 5) {
                ForEach(Array(files.enumerated()), id: \.offset) { _, link in
                    let location = link.location
                    AttachmentFileRow(name: link.name,
                                      kind: location.kind,
                                      size: link.size ?? AttachmentFileCache.cachedSize(for: location),
                                      status: coordinator.status(for: location),
                                      onOpen: { coordinator.open(location) },
                                      onRetry: { coordinator.open(location) })
                        .frame(maxWidth: 320)
                }
            }
            .padding(.top, 2)
        }
    }

    // MARK: Bot-to-bot

    @ViewBuilder
    private func botMessage(_ entry: TranscriptEntry) -> some View {
        let label = BotMessageLabel.presentation(for: entry,
            aliases: BotMessageLabel.profileAliases(for: app.model.bots), recipient: botID)
        if let label {
            let peer = label.peerProfile ?? label.senderProfile
            BotMessageRow(
                label: label,
                peer: peer,
                face: peer.flatMap { app.botFaces[$0] },
                identity: botID,
                avatarSize: Geometry.rosterAvatarCompact,
                showsDisclosure: true,
                animates: true,
                onOpenPair: { profile in pairPeer = profile },
                words: AnyView(
                    MobileMarkdownText(blocks: IncrementalMarkdown.parse(markdownCache.sanitized(label.body)),
                                       rawText: label.body)
                        .fixedSize(horizontal: false, vertical: true)
                ),
                reply: replyBody(of: label))
            .sheet(item: Binding(get: { pairPeer.map(PeerRef.init) },
                                 set: { pairPeer = $0?.id })) { peer in
                BotPairSheet(current: botID, peer: peer.id,
                             faces: app.botFaces,
                             displayName: { profile in
                                 app.model.bots.first { $0.id == profile }?.displayName
                                     ?? profile.capitalized
                             },
                             load: { await app.model.transfers(between: botID, and: peer.id) })
                .duneSheetChrome()
            }
        }
    }

    private func replyBody(of label: BotMessageLabel) -> AnyView? {
        guard let reply = label.reply,
              !reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return AnyView(
            MobileMarkdownText(blocks: IncrementalMarkdown.parse(markdownCache.sanitized(reply)),
                               rawText: reply)
                .fixedSize(horizontal: false, vertical: true)
        )
    }

    // MARK: Action card

    private func visibleAnchorY() -> CGFloat {
        guard rowSize.height > 0, rowFrame.height > 0 else { return 0.5 }
        let screen = UIScreen.main.bounds.height
        let visibleTop = max(rowFrame.minY, 96)
        let visibleBottom = min(rowFrame.maxY, screen - 150)
        let middle = (visibleTop + visibleBottom) / 2
        let unit = (middle - rowFrame.minY) / rowFrame.height
        return min(max(unit, 0.02), 0.98)
    }

    private func raiseActions(_ entry: TranscriptEntry) {
        let screen = UIScreen.main.bounds
        let anchorY = rowFrame.minY + visibleAnchorY() * rowFrame.height
        let spaceBelow = screen.height - anchorY
        let spaceAbove = anchorY
        opensAbove = spaceBelow < 360 && spaceAbove > spaceBelow
        Haptics.selection()
        showingActions = true
    }

    private func actionCard(_ entry: TranscriptEntry) -> some View {
        VStack(spacing: 0) {
            if canReact {
                QuickReactionRow(selected: reaction) { emoji in
                    onReact(emoji)
                    Haptics.selection()
                    showingActions = false
                }
                .padding(.horizontal, 6)
                .padding(.vertical, 3)
                menuDivider
            }
            actionRow("Reply", systemImage: "arrowshape.turn.up.left") {
                showingActions = false
                app.model.reply(to: entry)
            }
            actionRow("Copy", systemImage: "doc.on.doc") {
                UIPasteboard.general.string = entry.text
                Haptics.success()
                showingActions = false
            }
            actionRow("Select", systemImage: "text.cursor") {
                showingActions = false
                showingSelection = true
            }
            shareRow(entry)
            if entry.presentation == .commentary {
                actionRow(expansions.collapsedCommentary.contains(entry.id) ? "Expand" : "Collapse",
                          systemImage: "chevron.down") {
                    expansions.toggleCommentary(entry.id)
                    showingActions = false
                }
            }
            menuDivider.padding(.vertical, 4)
            actionRow(readAloudIsActive ? "Stop" : "Read",
                      systemImage: readAloudIsActive ? "stop.fill" : "speaker.wave.2") {
                if readAloudIsActive { onStopReadAloud() }
                else { onReadAloud(entry.text) }
                showingActions = false
            }
            if let code = Self.firstCodeBlock(in: entry.text) {
                actionRow("Copy code", systemImage: "chevron.left.forwardslash.chevron.right") {
                    UIPasteboard.general.string = code
                    Haptics.success()
                    showingActions = false
                }
            }
            if entry.role == .user, entry.botMessage == nil,
               BotMessageLabel.parse(entry.text) == nil,
               !turnRunning, entry.rowID != nil, let onEditAndResend {
                actionRow("Edit and resend", systemImage: "square.and.pencil") {
                    showingActions = false
                    onEditAndResend(entry)
                }
            }
            if !turnRunning, entry.rowID != nil, let onDelete {
                actionRow("Delete", systemImage: "trash", destructive: true) {
                    showingActions = false
                    onDelete(entry)
                }
            }
        }
        .padding(.vertical, 6)
        .frame(width: 248)
        .background(menuBackground)
        .clipShape(RoundedRectangle(cornerRadius: 22, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 22, style: .continuous)
            .strokeBorder(Color.white.opacity(0.12), lineWidth: 0.5))
        .presentationBackground(.clear)
    }

    private var menuBackground: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .fill(.ultraThinMaterial)
                .environment(\.colorScheme, .dark)
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .fill(Color.black.opacity(0.74))
        }
        .compositingGroup()
    }

    private var menuDivider: some View {
        Rectangle().fill(Color.white.opacity(0.14)).frame(height: 0.5).padding(.horizontal, 12)
    }

    private func shareRow(_ entry: TranscriptEntry) -> some View {
        ShareLink(item: entry.text) {
            menuRowLabel("Share", systemImage: "square.and.arrow.up")
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
    }

    private func actionRow(_ title: String,
                           systemImage: String,
                           destructive: Bool = false,
                           action: @escaping () -> Void) -> some View {
        Button(action: action) {
            menuRowLabel(title, systemImage: systemImage, destructive: destructive)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(title)
        .duneFocusQuiet()
    }

    private func menuRowLabel(_ title: String,
                              systemImage: String,
                              destructive: Bool = false) -> some View {
        HStack(spacing: 12) {
            Image(systemName: systemImage)
                .font(.system(size: 14, weight: .medium))
                .foregroundStyle(destructive ? Color.red : Color.white.opacity(0.72))
                .frame(width: 20, alignment: .center)
            Text(title)
                .font(TypeScale.font(TypeScale.md))
                .foregroundStyle(destructive ? Color.red : Color.white)
                .lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 14)
        .frame(height: 44)
        .contentShape(Rectangle())
    }

    static func firstCodeBlock(in text: String) -> String? {
        let lines = text.split(separator: "\n", omittingEmptySubsequences: false)
        guard let open = lines.firstIndex(where: { $0.trimmingCharacters(in: .whitespaces).hasPrefix("```") })
        else { return nil }
        let body = lines[(open + 1)...]
        guard let close = body.firstIndex(where: { $0.trimmingCharacters(in: .whitespaces).hasPrefix("```") })
        else { return nil }
        let code = lines[(open + 1)..<close].joined(separator: "\n")
        return code.isEmpty ? nil : code
    }

    // MARK: Native cards

    private var cardTheme: CardTheme {
        CardTheme(canvas: Tokens.canvas,
                  surface: Tokens.surface,
                  ink: Tokens.textPrimary,
                  mutedInk: Tokens.textMuted,
                  accent: Tokens.accent,
                  accentInk: Tokens.textPrimary,
                  danger: Tokens.danger,
                  border: Tokens.border,
                  radiusCard: Tokens.radiusCard,
                  radiusControl: Tokens.radiusControl)
    }

    @ViewBuilder
    private func cardRow(entry: TranscriptEntry, ref: CardRef) -> some View {
        Group {
            switch cardStates[ref.id] ?? .idle {
            case .loaded(let model):
                CardView(model: model, theme: cardTheme) { action in
                    choose(action, ref: ref, entry: entry)
                }
                .cardColumn()
                .padding(.vertical, 2)
            case .unavailable:
                VStack(spacing: 6) {
                    CardView(model: .unavailable(CardModel.unavailableMessage), theme: cardTheme)
                        .cardColumn()
                    Button("Retry loading card") {
                        Task { await loadCard(ref, entry: entry, rowID: row.id, retry: true) }
                    }
                    .frame(minHeight: 44)
                    .duneFocusQuiet()
                    .accessibilityIdentifier("retry-card-\(ref.id)")
                }
                .padding(.vertical, 2)
            case .idle, .loading:
                HStack(spacing: 8) {
                    ProgressView()
                    Text("Loading card…").font(.footnote)
                    Spacer(minLength: 0)
                }
                .frame(height: 44)
                .padding(.vertical, 2)
                .accessibilityIdentifier("loading-card-\(ref.id)")
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, row.layout.gap)
        .task(id: "\(app.model.selectedSessionID ?? "")|\(entry.messageID)|\(ref.id)|\(ref.kind)|\(ref.file)") {
            await loadCard(ref, entry: entry, rowID: row.id)
        }
    }

    private func loadCard(_ ref: CardRef, entry: TranscriptEntry, rowID: String,
                          retry: Bool = false) async {
        let active = CardsSettings.isEnabled && !(app.model.selectedSessionID ?? "").isEmpty
        guard active, let session = app.model.selectedSessionID,
              cardStates[ref.id] == nil || retry else { return }
        cardStates[ref.id] = .loading
        onCardState(rowID, .loading)
        let fetch: CardLoader.Fetch = { id, cardSession, message in
            try await app.model.fetchCard(id: id, session: cardSession, message: message)
        }
        let state: CardLoader.State
        if retry {
            state = await CardLoader.shared.retry(ref, session: session,
                                                   message: entry.messageID, using: fetch)
        } else {
            state = await CardLoader.shared.load(ref, session: session,
                                                  message: entry.messageID, using: fetch)
        }
        cardStates[ref.id] = state
        onCardState(rowID, state)
    }

    private func choose(_ action: Card.Action, ref: CardRef, entry: TranscriptEntry) {
        guard let session = app.model.selectedSessionID else { return }
        let state = CardLoader.shared.choose(action,
                                             cardID: ref.id,
                                             session: session,
                                             message: entry.messageID)
        cardStates[ref.id] = state
        NotificationCenter.default.post(name: .genUICardSend, object: nil,
                                        userInfo: ["text": action.send, "silent": true, "bot": botID])
    }

    // MARK: Reasoning

    private func reasoningRow(_ entry: TranscriptEntry) -> some View {
        let collapsed = expansions.collapsedReasoning.contains(entry.id)
        return VStack(alignment: .leading, spacing: 0) {
            Button {
                Haptics.selection()
                expansions.toggleReasoning(entry.id)
            } label: {
                HStack(spacing: 5) {
                    Text("Thought")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)
                    Image(systemName: collapsed ? "chevron.right" : "chevron.down")
                        .font(.system(size: 8, weight: .medium))
                        .foregroundStyle(Tokens.textTertiary)
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Thought")
            .accessibilityHint(collapsed ? "Expand thought" : "Collapse thought")
            .duneFocusQuiet()

            if !collapsed {
                Text(entry.text)
                    .font(TypeScale.font(TypeScale.sm))
                    .italic()
                    .foregroundStyle(Tokens.textMuted)
                    .lineSpacing(3)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.bottom, 8)
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, row.layout.gap)
    }

    // MARK: Tool rows

    private func toolRow(_ entry: TranscriptEntry) -> some View {
        ChatToolCard(entry: entry,
                     isRunning: runningToolIDs.contains(entry.id),
                     expanded: expansions.expandedTools.contains(entry.id),
                     messageID: entry.id,
                     cardWidth: max(1, rowWidth - Geometry.chatGutter * 2),
                     onOpen: { onOpenToolDetails(entry) },
                     onToggle: { expansions.toggleTool(entry.id) })
        .cardColumn()
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, row.layout.gap)
    }

    private func toolRunRow(_ run: ToolRun) -> some View {
        let expanded = expansions.expandedToolRuns.contains(run.id)
        let failures = ToolRunSummary.failures(in: run)
        let title = ToolRunSummary.title(count: run.count,
                                         isRunning: run.isRunning,
                                         failures: failures)
        return VStack(alignment: .leading, spacing: 8) {
            Button {
                withAnimation(.easeOut(duration: 0.16)) { expansions.toggleToolRun(run.id) }
            } label: {
                HStack(spacing: 8) {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 9, weight: .bold))
                        .rotationEffect(.degrees(expanded ? 90 : 0))
                        .foregroundStyle(Tokens.textTertiary)
                    Text(title)
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(failures > 0 ? Tokens.warning : Tokens.textSecondary)
                        .lineLimit(1)
                    if run.isRunning {
                        Circle().fill(Tokens.accent).frame(width: 5, height: 5).opacity(0.9)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: Tokens.radiusCard, style: .continuous)
                    .fill(Tokens.surface.opacity(expanded ? 0.85 : 0.5)))
            }
            .buttonStyle(.plain)
            .accessibilityLabel(title)
            .duneFocusQuiet()
            if expanded {
                VStack(alignment: .leading, spacing: 8) {
                    ForEach(run.entries) { entry in
                        ChatToolCard(entry: entry,
                                     isRunning: run.isRunning && runningToolIDs.contains(entry.id),
                                     expanded: expansions.expandedTools.contains(entry.id),
                                     messageID: entry.id,
                                     cardWidth: ToolCardLayout.cardWidth(rowWidth: rowWidth),
                                     onOpen: { onOpenToolDetails(entry) },
                                     onToggle: { expansions.toggleTool(entry.id) })
                    }
                }
                .padding(.leading, 2)
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, row.layout.gap)
    }

    // MARK: System, streaming, notices

    private func systemRow(_ entry: TranscriptEntry) -> some View {
        Text(entry.text)
            .font(TypeScale.font(TypeScale.sm))
            .foregroundStyle(Tokens.textTertiary)
            .multilineTextAlignment(.center)
            .frame(maxWidth: .infinity)
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.top, row.layout.gap)
    }

    private var streamingRow: some View {
        BotActivityHost(store: app.model.botActivityStore,
                        botID: app.model.selectedBot?.id) { activity, clock in
            MobileStreamingBubble(text: streamingText,
                                  bot: app.model.selectedBot?.id,
                                  color: app.model.selectedBot.flatMap { app.botFaces[$0.id]?.raw },
                                  activity: activity,
                                  clock: clock,
                                  step: liveToolPhrase,
                                  stepToken: liveToolToken)
        }
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.top, row.layout.gap)
    }

    private var pendingRequestsRow: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let request = app.model.pendingRequests.first {
                MobilePendingRequestCard(model: app.model,
                                         request: request,
                                         onExpand: onExpandApproval)
            }
            if app.model.pendingRequests.count > 1 {
                Text("\(app.model.pendingRequests.count - 1) more waiting behind this one")
                    .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                    .foregroundStyle(Tokens.warning)
                    .padding(.leading, 2)
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, row.layout.gap)
    }
}

// MARK: - Clamped body

/// A clamped text body whose expansion is owned by the shared expansion store, so the row model can
/// precompute the exact height for both states.
struct ChatClampedText: View {
    let text: String
    let messageID: String
    let isUser: Bool
    let expansions: ChatExpansionStore
    @State private var fullBlocks: [Block]?
    @State private var markdownCache = RowMarkdownCache()

    var body: some View {
        let source = TranscriptClamp.Body(text: text)
        Group {
            switch TranscriptClamp.plan(source) {
            case .whole:
                whole
            case .preview(let preview):
                if expansions.expandedBodies.contains(messageID) {
                    if isUser {
                        MobileSelectableText(attributed: MobileProse.plain(text), allowsSelection: false)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        MobileMarkdownText(blocks: fullBlocks ?? [], rawText: text)
                    }
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        if isUser {
                            MobileSelectableText(attributed: MobileProse.plain(preview.text), allowsSelection: false)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        } else {
                            MobileSelectableText(attributed: MobileProse.plain(preview.text, color: Tokens.textMuted, size: TypeScale.chatBody), allowsSelection: false)
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        Button {
                            expansions.toggleBody(messageID)
                        } label: {
                            Label(TranscriptClamp.showFullTitle(hiddenLines: preview.hiddenLines),
                                  systemImage: "arrow.down.right.and.arrow.up.left")
                                .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                                .foregroundStyle(Tokens.accentText)
                        }
                        .buttonStyle(.plain)
                        .accessibilityIdentifier("longMessageToggle")
                        .duneFocusQuiet()
                    }
                }
            }
        }
        .task(id: "\(messageID)|\(expansions.expandedBodies.contains(messageID))") {
            guard !isUser, expansions.expandedBodies.contains(messageID), fullBlocks == nil else { return }
            let clean = markdownCache.sanitized(text)
            fullBlocks = await Task.detached(priority: .userInitiated) {
                IncrementalMarkdown.parse(clean)
            }.value
        }
    }

    @ViewBuilder
    private var whole: some View {
        if isUser {
            MobileSelectableText(attributed: MobileProse.plain(text), allowsSelection: false)
                .frame(maxWidth: .infinity, alignment: .leading)
        } else {
            MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(text)),
                               rawText: text)
                .accessibilityLabel(text)
        }
    }
}

// MARK: - Tool card

struct ChatToolCard: View {
    let entry: TranscriptEntry
    let isRunning: Bool
    let expanded: Bool
    let messageID: String
    /// The card's own measured width, from the same `ToolCardLayout` contract the row model uses.
    let cardWidth: CGFloat
    /// Primary card tap: opens the full, selectable invocation/output details modal.
    let onOpen: () -> Void
    /// The separate preview disclosure: expands or hides the capped inline output.
    let onToggle: () -> Void

    private var name: String { ToolCardLayout.name(for: entry) }
    private var summary: String? { ToolCardLayout.summary(for: entry) }
    private var output: String? { ToolCardLayout.output(for: entry) }
    private var failed: Bool { ToolPayload.rememberedFailure(entry.tool?.detail) }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(spacing: 0) {
                Button {
                    Haptics.selection()
                    onOpen()
                } label: {
                    HStack(spacing: 8) {
                        statusMark
                        Text(name)
                            .font(Tokens.mono)
                            .foregroundStyle(Tokens.textPrimary)
                            .lineLimit(1)
                            .layoutPriority(1)
                        if let summary, !summary.isEmpty {
                            Text(summary)
                                .font(Tokens.mono)
                                .foregroundStyle(Tokens.textTertiary)
                                .lineLimit(1)
                                .truncationMode(.middle)
                        }
                        Spacer(minLength: 8)
                        Image(systemName: "chevron.right")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(Tokens.textTertiary)
                    }
                    .padding(.leading, 11)
                    .padding(.vertical, 8)
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Tool \(name), \(isRunning ? "running" : (failed ? "failed" : "done"))")
                .accessibilityHint("Opens the full command and output details")
                .accessibilityIdentifier("toolDetails-\(entry.id)")
                .duneFocusQuiet()

                if output != nil {
                    Button {
                        Haptics.selection()
                        onToggle()
                    } label: {
                        HStack(spacing: 3) {
                            Text(expanded ? "Hide preview" : "Preview")
                                .font(TypeScale.font(TypeScale.micro, weight: .semibold))
                            Image(systemName: "chevron.down")
                                .font(.system(size: 8, weight: .bold))
                                .rotationEffect(.degrees(expanded ? 180 : 0))
                        }
                        .foregroundStyle(Tokens.textSecondary)
                        .padding(.horizontal, 9)
                        .padding(.vertical, 7)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(expanded ? "Hide output preview" : "Show output preview")
                    .duneFocusQuiet()
                    .padding(.trailing, 4)
                } else {
                    Color.clear.frame(width: 9, height: 1)
                }
            }

            if expanded, let output {
                Hairline()
                // The body is measured by the same `ToolCardLayout` helper as the row height: the
                // visible viewport is content height (capped at `bodyLimit`) plus the fixed 40 pt
                // padding, and anything beyond scrolls instead of being clipped.
                let visible = min(ToolCardLayout.bodyLimit,
                                  ToolCardLayout.bodyContentHeight(output: output, cardWidth: cardWidth))
                ScrollView(.vertical, showsIndicators: visible > 0 && ToolCardLayout.bodyContentHeight(output: output, cardWidth: cardWidth) > ToolCardLayout.bodyLimit) {
                    ToolBodyView(text: output,
                                 font: Tokens.mono,
                                 color: Tokens.textSecondary,
                                 gutterColor: Tokens.textMuted)
                        .padding(10)
                        .background(RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                            .fill(Tokens.sheetInset))
                        .padding(10)
                }
                .frame(height: visible + ToolCardLayout.bodyChromeHeight)
                .scrollBounceBehavior(.basedOnSize)
            }
        }
        .cardSurface()
    }

    @ViewBuilder
    private var statusMark: some View {
        if isRunning {
            SpinningRing(color: Tokens.accent, size: 11, lineWidth: 1.5)
                .frame(width: 14, height: 14)
        } else {
            ZStack {
                Circle().fill(failed ? Tokens.dangerSoft : Tokens.controlActive)
                Image(systemName: failed ? "xmark" : "checkmark")
                    .font(.system(size: 7.5, weight: .bold))
                    .foregroundStyle(failed ? Tokens.danger : Tokens.textMuted)
            }
            .frame(width: 14, height: 14)
        }
    }
}

private struct ChatRowFrameKey: PreferenceKey {
    static var defaultValue: CGRect = .zero
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        let next = nextValue()
        if next != .zero { value = next }
    }
}
