import SwiftUI
import AVFoundation
import UIKit
import DuneKit
import DuneRender
import DuneUI
import DuneA2UI
import DuneCards

/// One row of the conversation.
///
/// The shapes are three: the user's message is a right-aligned tinted bubble,
/// the assistant is plain body text on the canvas (no bubble — a long answer in a bubble
/// is a wall inside a wall), and a tool result keeps the card the design system already
/// has. Markers come from the block layer so a list looks the same everywhere.
/// `.sheet(item:)` needs an identity; the peer's profile id is the identity.
struct PeerRef: Identifiable {
    let id: String
}

enum MobileTranscriptRowPart: Equatable {
    case complete
    case message
    case card(CardRef, index: Int)
    case metadata
}

struct MobileTranscriptRow: View {
    let entry: TranscriptEntry
    var transcriptPart: MobileTranscriptRowPart = .complete
    /// The bot's swatch, for the user's own bubble. Passed in: a row inside a lazy stack must not
    /// reach for a model, and the screen already knows whose conversation this is.
    var botTint: Color = Tokens.accentSoft
    /// Calls that have not finished. Inside a folded run the group says it once; the card still
    /// shows its own state, so a call that is still going does not look like one that is done.
    var running: Set<String> = []
    @EnvironmentObject private var app: AppEnvironment
    @State private var showingSelection = false
    @State private var commentaryExpanded = false
    /// The host's `@image:` / `@file:` references for this row, resolved once per row off the main
    /// actor. A body pass happens every 40 ms while a turn streams, and a parse (like the disk read
    /// it replaced) has no business in one.
    ///
    /// **Any role may carry them.** An image is not a user-only shape: a bot's reply names a
    /// picture the same way a stored prompt does, and the parse does not ask whose row it is.
    @State private var resolvedAttachments: [MessageAttachment] = []
    /// A bot's reply as drawing needs it: the words with its references and file links taken out,
    /// and the pictures it named. `nil` for a row that named none.
    @State private var replyScan: MessageAttachmentScan?
    /// The pictures the viewer is showing, if any.
    @State private var viewingImage: ViewedGallery?
    /// This row's markdown, parsed once per text rather than once per body pass.
    ///
    /// A body pass happens every time the model publishes — every 40 ms while a turn streams — and
    /// parsing every visible row's markdown on each of those was the single most expensive thing the
    /// phone did while reading a conversation (the jitter reported 2026-11-14).
    @State private var markdownCache = RowMarkdownCache()
    /// The blocks of a long message, parsed off the main actor when the reader opens it.
    ///
    /// Whether the row is open is `LongMessageBody`'s business — remembered per message id, so a row
    /// the lazy stack rebuilds agrees with the one that was tapped. This is only the work that answer
    /// asks for, and it is held here because it must not be shared with any other row.
    @State private var fullBlocks: [Block]?
    /// What the card markers in this row resolved to, keyed by card id.
    ///
    /// The shared `CardLoader` is the fetch-once cache; this is the copy the row repaints from,
    /// because a row inside a lazy stack is torn down long before the cache is.
    @State private var cardStates: [String: CardLoader.State] = [:]
    /// Fetches and opens the files this message names. One per row, so a PDF is downloaded once and
    /// the quiet "not there yet" state survives a re-render.
    @StateObject private var attachments = AttachmentOpenCoordinator()
    /// The bot whose conversation this row is in — the near side of a bot-to-bot exchange.
    var botID: String = ""
    /// The other bot, when the pair sheet is open.
    @State private var pairPeer: String?

    /// Every picture this message carries, and which one was tapped — `ImageViewer` pages through
    /// the rest, so a message with three photographs no longer means closing and reopening.
    struct ViewedGallery: Identifiable {
        let id = UUID()
        let items: [ImageViewer.Item]
        let startIndex: Int
    }
    /// The compact action card, raised by a long press on a message.
    @State private var showingActions = false
    /// Where this row sits on screen, so the card can open on the side that has room.
    @State private var rowFrame: CGRect = .zero
    /// The row's size, needed to turn a touch into a unit point.
    @State private var rowSize: CGSize = .zero
    /// True when the card must open *above* the message.
    ///
    /// A word-processor's worth of text sits under a long press at the bottom of the screen: with the
    /// card always opening below, iOS had nowhere to put it and clipped the top of the content — the
    /// six reactions vanished and only slivers of colour showed. The side is decided before the
    /// popover is asked for, from the row's own frame.
    @State private var opensAbove = false
    /// Read aloud for previews and UI tests, where there is no screen to hand in the conversation
    /// controller. The real transcript passes `onReadAloud`/`onStopReadAloud` instead.
    private static let fallbackSpeaker = AVSpeechSynthesizer()

    /// The emoji this message wears, and the way to change it.
    ///
    /// Both come from the screen: a value, and a closure that reports the glyph that was tapped. A
    /// row inside a lazy stack is rebuilt from its inputs, so a row that reached into a model it
    /// does not observe never repainted when the other device reacted — its badge arrived only on
    /// the next scroll or relaunch, which read as "reactions do not sync". The key itself is the
    /// model's business (`reaction(forRowID:entryID:)`), so this shell never spells one and the two
    /// apps cannot disagree about which message a reaction belongs to.
    var reaction: String? = nil
    var onReact: (String) -> Void = { _ in }
    /// Whether a conversation is open: with none there is nothing to key a reaction by.
    var canReact: Bool = false
    /// "Edit and resend" and "Delete", run by the model — it holds the confirmation, the host call
    /// and the re-resume. A row inside a lazy stack is torn down as it scrolls, so it owns none of
    /// that (the same reason `onReact` is a closure).
    ///
    /// Declared last, after `canReact`, so the memberwise initialiser's argument order is the order
    /// the transcript passes them in.
    var onEditAndResend: ((TranscriptEntry) -> Void)? = nil
    var onDelete: ((TranscriptEntry) -> Void)? = nil
    /// Whether a turn is answering in this conversation. Both destructive verbs are withheld while it
    /// is — a message still being written is not a message to retire, and the host refuses it anyway.
    /// The streaming bubble is not a row at all, so it can carry no menu either way.
    var turnRunning: Bool = false
    /// Read aloud, run by the conversation screen: the screen owns the one speech controller, so a
    /// tap stops whatever was speaking before this row starts. A row in a lazy stack must not own
    /// that state. Defaults keep previews working with the system voice.
    var readAloudIsActive: Bool = false
    var onReadAloud: (String) -> Void = { text in
        MobileTranscriptRow.fallbackSpeaker.stopSpeaking(at: .immediate)
        MobileTranscriptRow.fallbackSpeaker.speak(AVSpeechUtterance(string: text))
    }
    var onStopReadAloud: () -> Void = {
        MobileTranscriptRow.fallbackSpeaker.stopSpeaking(at: .immediate)
    }
    /// Present the real sources behind this message, when the screen has any.
    ///
    /// Nil is the honest default: a transcript row carries no citation list today, and the menu
    /// must not grow a "View sources" row that closes onto nothing. A caller that can actually
    /// present sources passes the closure; every other call site leaves the row out.
    var onViewSources: (() -> Void)? = nil

    var body: some View {
        Group {
            switch transcriptPart {
            case .metadata:
                metadataRow
            case .card(let ref, _):
                cardView(ref)
                    .padding(.horizontal, Geometry.chatGutter)
                    .padding(.vertical, 4)
                    .task(id: cardTaskKey(for: ref)) { await loadCard(ref) }
            case .complete, .message:
                VStack(alignment: entry.role == .user ? .trailing : .leading, spacing: 4) {
                    rowContent
                        .onAppear(perform: wireAttachmentOpener)
                    if transcriptPart == .complete, let emoji = reaction {
                        Button(emoji) { onReact(emoji) }
                            .accessibilityLabel("Remove your \(ReactionEmoji.name(emoji)) reaction")
                            .duneFocusQuiet()
                    }
                }
            }
        }
        // A long press raises one small card: the six reactions on top, the verbs under them.
        .background(
            GeometryReader { geo in
                Color.clear
                    .preference(key: RowFrameKey.self, value: geo.frame(in: .global))
                    .onAppear { rowSize = geo.size }
                    .onChange(of: geo.size) { _, size in rowSize = size }
            }
        )
        .onPreferenceChange(RowFrameKey.self) { rowFrame = $0 }
        // Once per row, off the main actor: a body pass must never be a parse, let alone a read.
        // `id: entry.id` keeps it to the message this row actually draws.
        .task(id: entry.id) {
            if transcriptPart == .complete || transcriptPart == .message {
                await resolveReferencedAttachments()
            }
        }
        .popover(isPresented: $showingActions,
                 attachmentAnchor: .point(anchorPoint),
                 arrowEdge: opensAbove ? .bottom : .top) {
            actionCard
                .presentationCompactAdaptation(.popover)
        }
        // The viewer fills the screen: a picture at 132 pt is a preview, not the picture.
        .fullScreenCover(item: $viewingImage) { gallery in
            ImageViewer(items: gallery.items,
                        startIndex: gallery.startIndex,
                        canExport: false) { viewingImage = nil }
                .preferredColorScheme(.dark)
            .duneSheetChrome()
        }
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
        .sheet(isPresented: $showingSelection) {
            NavigationStack {
                ScrollView {
                    MobileSelectableText(attributed: MobileProse.plain(entry.text), allowsSelection: true)
                        .padding()
                }
                .navigationTitle("Select Text")
                .navigationBarTitleDisplayMode(.inline)
                .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { showingSelection = false }.duneFocusQuiet() } }
            }
            .duneSheetChrome()
        }
    }

    private var metadataRow: some View {
        HStack(spacing: 8) {
            if entry.role == .user { Spacer(minLength: 0) }
            messageTime
            if let emoji = reaction {
                Button(emoji) { onReact(emoji) }
                    .accessibilityLabel("Remove your \(ReactionEmoji.name(emoji)) reaction")
                    .duneFocusQuiet()
            }
            if entry.role != .user { Spacer(minLength: 0) }
        }
        .frame(maxWidth: .infinity, alignment: entry.role == .user ? .trailing : .leading)
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.vertical, 2)
    }

    @ViewBuilder
    private var rowContent: some View {
        if entry.role == .user || entry.role == .assistant {
            content
        } else {
            content.contextMenu { menu }
        }
    }

    @ViewBuilder
    private var content: some View {
        // One bot speaking to another is its own row on both chats, and it is checked before the
        // role: the sender's copy is an `assistant` row of its own words and would otherwise be
        // drawn as this bot's answer.
        if let bot = entry.botMessage {
            botMessageRow(bot.label)
        } else {
            switch entry.role {
            case .user:
                // A message another bot wrote lands here as a user row, because it is one: it arrived in
                // this bot's conversation. It is not the owner's, though, so it is drawn with the sender's
                // face and name instead of as a bubble the owner typed (asked for 2026-11-15).
                if let label = BotMessageLabel.parse(entry.text) {
                    botMessageRow(label)
                } else {
                    userBubble
                }
            case .assistant:
                assistant
            case .tool:
                toolResult
            case .reasoning:
                MobileReasoningBlock(text: entry.text, standaloneMenu: false, messageID: entry.id)
            case .system:
                systemNote
            }
        }
    }

    /// Open one long body: parse once, off the main actor, then draw.
    ///
    /// `IncrementalMarkdown.parse` is pure and `Block` is `Sendable`, so the parse does not need the
    /// main actor. `fullBlocks == nil` is the guard, so a remembered row that is drawn again parses
    /// once and not once per body pass — and the answer is this row's own `@State`, so no other row
    /// re-renders when it lands. Nothing here touches the transcript: every other row's markdown is
    /// its own, keyed by its own text.
    private func openLongBody(_ text: String) {
        Task { await parseLongBody(text) }
    }

    private func parseLongBody(_ text: String) async {
        // Only a bot's prose is markdown; the owner's words and a system line are plain text,
        // whatever their length, so they need no blocks and report themselves ready at once.
        guard entry.role == .assistant, fullBlocks == nil else { return }
        let blocks = await Task.detached(priority: .userInitiated) {
            IncrementalMarkdown.parse(text)
        }.value
        fullBlocks = blocks
    }

    /// `Message from <face> Cody` above the words — one side of a bot-to-bot exchange.
    ///
    /// The drawing is shared with the Mac (`DuneUI.BotMessageRow`): the other bot's face, its name,
    /// the direction it travelled, the reply when this is the sender's copy. Only the body is this
    /// shell's own, because the phone renders markdown its own way.
    @ViewBuilder
    private func botMessageRow(_ label: BotMessageLabel) -> some View {
        let label = BotMessageLabel.presentation(for: entry,
            aliases: BotMessageLabel.profileAliases(for: app.model.bots), recipient: botID) ?? label
        // The *other* bot: the sender on the receiver's chat, the target on the sender's. Drawing
        // this bot's own face on an outgoing row would make it read as the owner's message.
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
            reply: replyBody(of: label)
        )
    }

    /// The answer under the sender's copy of an exchange, rendered as the words above it are.
    private func replyBody(of label: BotMessageLabel) -> AnyView? {
        guard let reply = label.reply,
              !reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return AnyView(
            MobileMarkdownText(blocks: IncrementalMarkdown.parse(markdownCache.sanitized(reply)),
                               rawText: reply)
                .fixedSize(horizontal: false, vertical: true)
        )
    }

    @ViewBuilder
    private var menu: some View {
        // The same rows the Mac's menu builds, through the same helper: one icon per verb, and no
        // way to add a row without one (`MessageMenuRow` takes `symbol:` by requirement).
        if entry.role == .user || entry.role == .assistant {
            MessageMenuRow.action("Select Text", symbol: "text.cursor") { showingSelection = true }
            MessageMenuRow.action("Read Aloud", symbol: "speaker.wave.2") {
                if readAloudIsActive {
                    onStopReadAloud()
                } else {
                    onReadAloud(entry.text)
                }
            }
            MessageMenuRow.action("Reply", symbol: "arrowshape.turn.up.left") {
                app.model.reply(to: entry)
            }
        }
        MessageMenuRow.share(entry.text)
        MessageMenuRow.action("Copy message", symbol: "doc.on.doc") {
            UIPasteboard.general.string = entry.text
            Haptics.success()
        }

        if let code = Self.firstCodeBlock(in: entry.text) {
            MessageMenuRow.action("Copy code block", symbol: "chevron.left.forwardslash.chevron.right") {
                UIPasteboard.general.string = code
                Haptics.success()
            }
        }

        // Delete on any message, and the owner's own words can be rewritten. `turnRunning` withholds
        // both while a turn is answering, and a row with no durable id has nothing to address.
        let ownerTyped = entry.role == .user && entry.botMessage == nil
            && BotMessageLabel.parse(entry.text) == nil
        if ownerTyped, !turnRunning, entry.rowID != nil, let onEditAndResend {
            MessageMenuRow(.editAndResend {
                showingActions = false
                onEditAndResend(entry)
            })
        }
        if !turnRunning, entry.rowID != nil, let onDelete {
            MessageMenuRow(.deleteMessage {
                showingActions = false
                onDelete(entry)
            })
        }
    }

    // MARK: Action card

    /// Where the card's arrow points: the middle of the part of this message you can actually see.
    ///
    /// Anchoring to the row's whole rectangle is right for a one-line bubble and wrong for a long
    /// message — that rectangle can start above the header and end under the composer, so "above the
    /// row" means the top of the page. Measuring the *visible* slice keeps the card beside the text
    /// the reader is looking at, and it needs no gesture: a `DragGesture` on every row competed with
    /// the scroll view for each touch and stopped the chat scrolling altogether.
    private func visibleAnchorY() -> CGFloat {
        guard rowSize.height > 0, rowFrame.height > 0 else { return 0.5 }
        let screen = UIScreen.main.bounds.height
        let visibleTop = max(rowFrame.minY, 96)
        let visibleBottom = min(rowFrame.maxY, screen - 150)
        let middle = (visibleTop + visibleBottom) / 2
        let unit = (middle - rowFrame.minY) / rowSize.height
        return min(max(unit, 0.02), 0.98)
    }

    private var anchorPoint: UnitPoint { UnitPoint(x: 0.5, y: visibleAnchorY()) }

    /// Open the card on whichever side has room for it.
    private func raiseActions() {
        // The card is ~360 pt tall with the reaction strip and the primary/contextual rows; it
        // opens above the visible slice when there is less room than that below it.
        let screen = UIScreen.main.bounds
        let anchorY = rowFrame.minY + visibleAnchorY() * rowSize.height
        let spaceBelow = screen.height - anchorY
        let spaceAbove = anchorY
        opensAbove = spaceBelow < 360 && spaceAbove > spaceBelow
        Haptics.selection()
        showingActions = true
    }

    /// The card a long press raises: the six reactions on top, then the verbs.
    ///
    /// The phone's reference is a rounded, dark, translucent menu: reactions stay on the top strip,
    /// and the rows are ordered Reply, Copy, Select, Share, with a leading SF Symbol aligned down
    /// one column. Everything the card already offered — Read/Stop, Copy code, Edit and resend,
    /// Delete — is still here, under a divider after the four primary verbs, so the reference order
    /// is never achieved by deleting a callback. `View sources` appears only when the screen has a
    /// real source action to run (`onViewSources`); the default call sites leave it out.
    ///
    /// The system menu this replaced drew a full-height icon list for six verbs and put the
    /// reactions behind another menu, so a person who wanted to react pressed two things. Here the
    /// emoji are the first thing under the thumb.
    private var actionCard: some View {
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
            shareRow
            if let onViewSources {
                actionRow("View sources", systemImage: "doc.text.magnifyingglass") {
                    showingActions = false
                    onViewSources()
                }
            }

            menuDivider
                .padding(.vertical, 4)

            actionRow(readAloudIsActive ? "Stop" : "Read",
                      systemImage: readAloudIsActive ? "stop.fill" : "speaker.wave.2") {
                if readAloudIsActive {
                    onStopReadAloud()
                } else {
                    onReadAloud(entry.text)
                }
                showingActions = false
            }
            if let code = Self.firstCodeBlock(in: entry.text) {
                actionRow("Copy code", systemImage: "chevron.left.forwardslash.chevron.right") {
                    UIPasteboard.general.string = code
                    Haptics.success()
                    showingActions = false
                }
            }
            // The owner's own words go back into the composer. Both verbs are withheld while a
            // turn is answering, and the caller decides whether the host offers them at all.
            if entry.role == .user, entry.botMessage == nil, BotMessageLabel.parse(entry.text) == nil,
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
        .overlay(
            RoundedRectangle(cornerRadius: 22, style: .continuous)
                .strokeBorder(Color.white.opacity(0.12), lineWidth: 0.5)
        )
        // The dark rounded card is ours; the popover's own paper would draw a second frame around
        // it on a light wallpaper.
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
        Rectangle()
            .fill(Color.white.opacity(0.14))
            .frame(height: 0.5)
            .padding(.horizontal, 12)
    }

    private var shareRow: some View {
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

    /// One leading glyph and one title, on one baseline, so the menu reads as a column of verbs
    /// rather than a ragged list. The 44 pt row is the reference's thumb-sized rhythm.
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

    /// The first fenced block, so a long answer with code does not force a whole-message copy.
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

    // MARK: User

    private var userBubble: some View {
        HStack(alignment: .bottom, spacing: 8) {
            Spacer(minLength: 44)
            VStack(alignment: .trailing, spacing: 6) {
                // What was sent with the words: pictures as pictures, documents as rows that open.
                // Without this the chat looked like the attachment had never gone anywhere.
                //
                // Two sources, and they are different questions. `entry.attachments` is what *this*
                // device sent and still holds. The references are what the host stored, which is all
                // a *different* device ever sees — the reason a photo taken on this phone shows up
                // on the Mac at all. Both go through the same renderer, because the reference is
                // the same string whichever device wrote it.
                if !entry.attachments.isEmpty {
                    sentAttachments
                } else if !resolvedAttachments.isEmpty {
                    // The closures are this row's own methods: an escaping closure may not reach a
                    // view's properties without `self.`, and the phone's two verbs (its viewer, its
                    // share sheet) are worth one place each.
                    ReferenceAttachmentsView(
                        attachments: resolvedAttachments,
                        profile: attachmentProfile,
                        // Memory only: a disk read here would be one in a body pass, and a body pass
                        // happens 25 times a second while a turn streams.
                        // Same key the reader (and the upload path) store under: profile + reference,
                        // never the bare name — two profiles may hold the same file name.
                        cachedBytes: { reference in
                            AttachmentByteCache.data(for: reference.cacheKey(profile: attachmentProfile))
                        },
                        load: loadReference,
                        onOpenImage: showPicture,
                        onOpenFile: showFile)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }
                // An attachment-only send has no sentence left once the references are stripped:
                // the pictures and the clock are the whole bubble.
                if !entry.displayText.isEmpty { bubbleText }
                if transcriptPart == .complete { messageTime }
            }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    /// What this device sent, which is the half that carries bytes in hand.
    ///
    /// The other half is `resolvedAttachments`: whatever this device did not send, the host stores
    /// as a path (`@image:…`, `@file:…`, the `📎` block), and that path is the only thing a *second*
    /// device has. `MessageRefs.attachments` is the one parser both shells use.
    private var bubbleAttachments: [SentAttachment] { entry.attachments }

    /// The files this row names, parsed off the main actor and once per row.
    ///
    /// The role decides which shapes a row can carry, never whether it may carry one: a bot's reply
    /// names pictures the same way a stored prompt does.
    private func resolveReferencedAttachments() async {
        guard entry.attachments.isEmpty else { return }
        let entry = self.entry
        let role = entry.role
        // A tool row's pictures are in the result it shows, not in its one-line label.
        let text = role == .tool ? entry.text + "\n" + (entry.tool?.detail ?? "") : entry.text
        let parsed = await Task.detached(priority: .userInitiated) { () -> MessageAttachmentScan? in
            switch role {
            case .user:
                // The owner's own shape, unchanged: `@image:` / `@file:` lines and nothing else.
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

    /// The profile a reference belongs to: this row's bot, or the one on screen when the row has
    /// none of its own. The host resolves a path inside *this* profile, so a wrong one is a 404.
    private var attachmentProfile: String {
        botID.isEmpty ? (app.model.selectedBotID ?? "") : botID
    }

    /// One attachment's bytes: the caches, then the host, through the route that resolves a
    /// reference inside this bot's profile.
    private func loadReference(_ reference: MessageAttachment) async throws -> Data {
        let model = app.model
        let profile = attachmentProfile
        return try await AttachmentReferenceReader.bytes(for: reference, profile: profile) { location in
            try await model.attachmentFile(for: location)
        }
    }

    /// A picture the host had: the phone's viewer, on that one picture.
    private func showPicture(_ reference: MessageAttachment, data: Data) {
        viewingImage = ViewedGallery(items: [ImageViewer.Item(data: data, name: reference.name)],
                                     startIndex: 0)
    }

    /// A file the host had: the system share sheet, which is what every other file row here opens
    /// with (it offers Quick Look among its actions).
    private func showFile(_: MessageAttachment, url: URL) {
        MobileAttachmentShare.present(url)
    }

    /// Thumbnails arrive with the message, in the order they were attached.
    private var sentAttachments: some View {
        VStack(alignment: .trailing, spacing: 4) {
            ForEach(bubbleAttachments.filter { $0.isImage }) { attachment in
                if let data = attachment.imageData {
                    // A tap on a picture opens it: the thumbnail promises the full image is here.
                    // The whole message's pictures go with it, so the viewer can page.
                    Button {
                        openImage(attachment)
                    } label: {
                        AttachmentThumbnail(data: data, size: 132)
                            .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
                            .overlay(
                                RoundedRectangle(cornerRadius: 12, style: .continuous)
                                    .strokeBorder(Tokens.borderStrong, lineWidth: 1)
                            )
                            .overlay(alignment: .bottomTrailing) {
                                Image(systemName: "arrow.up.left.and.arrow.down.right")
                                    .font(.system(size: 9, weight: .semibold))
                                    .foregroundStyle(Tokens.textSecondary)
                                    .padding(4)
                                    .background(Tokens.canvas.opacity(0.7), in: Circle())
                                    .padding(6)
                            }
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Attached image \(attachment.name)")
                    .accessibilityHint("Opens the image")
                    .duneFocusQuiet()
                } else {
                    // This device does not hold the bytes: the reference branch above draws it, from
                    // the host, with a named chip until they arrive. Here the file is named, not
                    // invented.
                    attachmentChip(attachment.name)
                }
            }
            ForEach(bubbleAttachments.filter { !$0.isImage }) { attachment in
                sentFileRow(attachment)
            }
        }
    }

    /// Every picture of this message that has bytes on the device, in attachment order.
    ///
    /// What is missing is being fetched from the host: a picture with no bytes is a chip, not a
    /// thumbnail, so it is not in the gallery either — the pages are only the pictures that are here.
    private var viewableImages: [(attachment: SentAttachment, data: Data)] {
        bubbleAttachments
            .filter { $0.isImage }
            .compactMap { attachment in
                guard let data = attachment.imageData else { return nil }
                return (attachment: attachment, data: data)
            }
    }

    /// Open the viewer on this picture, with its neighbours behind it.
    private func openImage(_ attachment: SentAttachment) {
        let pictures = viewableImages
        let start = pictures.firstIndex { $0.attachment.id == attachment.id } ?? 0
        viewingImage = ViewedGallery(items: pictures.map { ImageViewer.Item(data: $0.data, name: $0.attachment.name) },
                                     startIndex: start)
    }

    /// One file named, for a bubble that has no picture to draw.
    private func attachmentChip(_ name: String) -> some View {
        HStack(spacing: 5) {
            Image(systemName: "doc")
                .font(.system(size: 10))
            Text(name)
                .font(TypeScale.font(TypeScale.sm))
                .lineLimit(1)
        }
        .foregroundStyle(Tokens.textSecondary)
        .padding(.horizontal, 9)
        .padding(.vertical, 5)
        .background(Tokens.surface, in: Capsule())
    }

    // MARK: Files

    /// One file the person sent: its type's symbol, its name, its size, and a press that opens it.
    ///
    /// Only pictures are cached at send time, so a PDF is fetched back when it is pressed, over the
    /// same name-keyed route the pictures already use.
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

    /// The files a bot's reply linked that are not pictures, each drawn as a row.
    ///
    /// A picture is not one of these: it is a *thumbnail*, drawn by `ReferenceAttachmentsView` in
    /// the shape the owner's own pictures take. This is the doc half, and only the doc half.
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

    /// Hands the row's fetch and the phone's viewer to the one coordinator it shares.
    private func wireAttachmentOpener() {
        let model = app.model
        attachments.loader = { location in try await model.attachmentFile(for: location) }
        attachments.present = { url in MobileAttachmentShare.present(url) }
    }

    private var bubbleText: some View {
        HStack(alignment: .bottom, spacing: 8) {
            Group {
                // A pasted log the owner sent: the same bubble, and past fifty lines the same
                // clamp every other body takes. Collapsed it is plain `Text` — the
                // `MobileSelectableText` below would build an attributed string over the whole
                // message, which is the row that froze the scroll.
                ClampedBody(TranscriptClamp.Body(text: entry.displayText),
                            messageID: entry.id,
                            alignment: .leading,
                            font: TypeScale.font(TypeScale.chatBody),
                            whole: {
                                MobileSelectableText(attributed: MobileProse.plain(entry.displayText,
                                                                                   color: Tokens.textPrimary,
                                                                                   size: TypeScale.chatBody))
                            },
                            expanded: {
                                // The owner's own words were never markdown: opened out, they are
                                // one plain, selectable text — no blocks, nothing to parse.
                                Text(entry.displayText)
                                    .font(TypeScale.font(TypeScale.chatBody))
                                    .foregroundStyle(Tokens.textPrimary)
                                    .lineSpacing(TypeScale.chatLineSpacing)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            })
            }
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, Geometry.bubblePaddingH)
                .padding(.vertical, Geometry.bubblePaddingV)
                // The bot's own colour: the phone shows one conversation at a time, but the
                // bubble is the one place that says which bot it is without a name on screen.
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusBubble, style: .continuous)
                        .fill(botTint.opacity(0.16))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Tokens.radiusBubble, style: .continuous)
                        .strokeBorder(botTint.opacity(0.45), lineWidth: 1)
                )
                .contentShape(RoundedRectangle(cornerRadius: Tokens.radiusBubble, style: .continuous))
                .onLongPressGesture(minimumDuration: 0.35) { raiseActions() }
        }
        .frame(maxWidth: .infinity, alignment: .trailing)
    }

    // MARK: Assistant

    /// Every A2UI surface this reply carries, in order.
    private var surfacePayloads: [A2UISurfacePayload] { A2UIMarker.surfaces(in: entry.text) }

    /// Every native card marker this reply carries, and the prose with those lines taken out.
    ///
    /// Parsed before the genui check below on purpose: a reply carries a card, a `::blocks` board
    /// or neither, and only the card path knows which of its own lines to strip.
    private var cardScan: CardScan { CardMarker.scan(WorkspaceLinkScan.scan(entry.text).prose) }

    /// `cards.enabled`, read per body pass. Off is today's behaviour: the marker line stays text,
    /// nothing is stripped and nothing is fetched.
    private var cardsEnabled: Bool { CardsSettings.isEnabled }

    /// Whether this row can actually draw: the flag on, and a session to resolve the files in.
    private var cardsActive: Bool { cardsEnabled && !(app.model.selectedSessionID ?? "").isEmpty }

    /// The app's palette for the card renderer, mapped here because `DuneCards` must not import
    /// `DuneUI` — the values travel in, never the module.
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

    /// Changes when the cards (or their session) do, so the reads are asked for once the markers
    /// exist. Never a timer: P1 does not poll.
    private func cardTaskKey(for ref: CardRef) -> String {
        guard cardsActive else { return "" }
        return "\(app.model.selectedSessionID ?? "")|\(ref.id)|\(entry.messageID)|\(ref.kind)|\(ref.file)"
    }

    private var cardTaskKey: String {
        guard cardsActive else { return "" }
        let session = app.model.selectedSessionID ?? ""
        return ([session] + cardScan.refs.map(\.id)).joined(separator: "\u{1F}")
    }

    private var assistant: some View {
        // A bot-made file arrives as a link to the workspace route: it is taken out of the prose
        // and drawn as a row, exactly like a file the person attached; with no link the reply is
        // `entry.text` untouched.
        //
        // A picture the bot *sends* arrives the same way — that link, or an `@image:` line — and
        // `replyScan` is where the references left the words. Either way the pictures land in
        // `resolvedAttachments` and draw through the one renderer, in the one thumbnail shape the
        // owner's own pictures use.
        let files = replyScan.map { scan in
            WorkspaceLinkScan(prose: scan.body, links: WorkspaceLinkScan.scan(entry.text).links)
        } ?? WorkspaceLinkScan.scan(entry.text)
        // Card markers are separate blocks: only the prose gets the reply bubble, cards draw
        // as their own surfaces below it, and the timestamp sits outside both.
        let cardSeparate = usesSeparateCardBubble
        let content = VStack(alignment: .leading, spacing: 2) {
            // An A2UI surface arrives as one `::a2ui{…}` line: the compiled, validated wire JSON
            // the plugin produced. The prose around it is the reply; the surfaces are drawn in its
            // place, in order. Turning `a2ui.surfaces.disabled` on falls through to `::blocks`.
            if A2UISurfaceSettings.isEnabled, !surfacePayloads.isEmpty {
                let prose = A2UIMarker.textWithoutMarkers(files.prose)
                if !prose.isEmpty {
                    ClampedBody(TranscriptClamp.Body(text: prose),
                                messageID: entry.id,
                                font: TypeScale.font(TypeScale.chatBody),
                                expandedReady: fullBlocks != nil,
                                onOpen: { openLongBody(prose) },
                                whole: {
                                    MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(prose)), rawText: prose)
                                        .accessibilityLabel(prose)
                                },
                                expanded: {
                                    MobileMarkdownText(blocks: fullBlocks ?? [], rawText: prose)
                                })
                        .padding(.vertical, 4)
                }
                // Every surface, not just the first: dropping the rest made their cards vanish.
                ForEach(Array(surfacePayloads.enumerated()), id: \.offset) { _, payload in
                    A2UISurfaceView(payload: payload)
                        .cardColumn()
                        .padding(.vertical, 2)
                }
            } else if cardsActive, !cardScan.refs.isEmpty {
                // Card surfaces are their own transcript rows. The message row keeps only its
                // prose; the table gives every asynchronous card a separate height/anchor.
                if transcriptPart == .message {
                    cardProse(cardScan)
                } else {
                    cardBubble(cardScan)
                }
            } else if let boardID = GenUITag.boardID(in: files.prose) {
                // A `::blocks{id="…"}` line is a directive, not prose: the plugin's board is drawn in
                // its place, and the tag itself never appears in the transcript.
                let prose = GenUITag.textWithoutTags(files.prose)
                if !prose.isEmpty {
                    ClampedBody(TranscriptClamp.Body(text: prose),
                                messageID: entry.id,
                                font: TypeScale.font(TypeScale.chatBody),
                                expandedReady: fullBlocks != nil,
                                onOpen: { openLongBody(prose) },
                                whole: {
                                    MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(prose)), rawText: prose)
                                        .accessibilityLabel(prose)
                                },
                                expanded: {
                                    MobileMarkdownText(blocks: fullBlocks ?? [], rawText: prose)
                                })
                        .padding(.vertical, 4)
                }
                GenUICard(blockID: boardID)
                    .cardColumn()
                    .padding(.vertical, 2)
            } else {
                Group {
                    // The reply's prose, clamped: past fifty lines (or four thousand characters, or
                    // forty code spans) it is the shared preview, and the markdown renderer is not
                    // built at all until the reader asks for it. Below the line, nothing changed.
                    ClampedBody(TranscriptClamp.Body(text: files.prose),
                                messageID: entry.id,
                                font: TypeScale.font(TypeScale.chatBody),
                                expandedReady: fullBlocks != nil,
                                onOpen: { openLongBody(files.prose) },
                                whole: {
                                    MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(files.prose)),
                                                       rawText: files.prose)
                                        .accessibilityLabel(files.prose)
                                },
                                expanded: {
                                    MobileMarkdownText(blocks: fullBlocks ?? [], rawText: files.prose)
                                })
                }
                .padding(.vertical, 4)
                .contentShape(Rectangle())
                .onLongPressGesture(minimumDuration: 0.35) { raiseActions() }
            }

            // What the reply sent: pictures as thumbnails that open the viewer, anything else as a
            // chip — the same view, the same box, the same tap the owner's own pictures take.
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
        // The reply prose is one rounded block against the canvas; cards are never inside it.
        let shaped = Group {
            if cardSeparate { content } else { content.replyBubble() }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .task(id: cardTaskKey) {
            if transcriptPart == .complete { await loadCards() }
        }
        return Group {
            if entry.presentation == .commentary {
                DisclosureGroup(isExpanded: $commentaryExpanded) {
                    VStack(alignment: .leading, spacing: 4) {
                        shaped
                        if transcriptPart == .complete { messageTime }
                    }
                } label: {
                    Label("Working notes · \(entry.commentaryUpdateCount) updates", systemImage: "text.alignleft")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textTertiary)
                }
            } else {
                VStack(alignment: .leading, spacing: 4) {
                    shaped
                    if transcriptPart == .complete { messageTime }
                }
            }
        }
    }

    /// A `::card{…}` reply draws its prose in the reply bubble and each card outside it as its
    /// own surface. A2UI and GenUI replies keep their own layout.
    private var usesSeparateCardBubble: Bool {
        guard cardsActive, !cardScan.refs.isEmpty,
              !(A2UISurfaceSettings.isEnabled && !surfacePayloads.isEmpty) else { return false }
        return GenUITag.boardID(in: WorkspaceLinkScan.scan(entry.text).prose) == nil
    }

    // MARK: Native cards

    /// Prose-only companion to the separate card rows. It retains the normal clamp and bubble
    /// surface; fetching or laying out a card cannot change this message row's height.
    @ViewBuilder
    private func cardProse(_ scan: CardScan) -> some View {
        if !scan.prose.isEmpty {
            ClampedBody(TranscriptClamp.Body(text: scan.prose, cardKinds: scan.refs.map(\.kind)),
                        messageID: entry.id,
                        font: TypeScale.font(TypeScale.chatBody),
                        expandedReady: fullBlocks != nil,
                        onOpen: { openLongBody(scan.prose) },
                        whole: {
                            MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(scan.prose)), rawText: scan.prose)
                                .accessibilityLabel(scan.prose)
                        },
                        expanded: {
                            MobileMarkdownText(blocks: fullBlocks ?? [], rawText: scan.prose)
                        })
                .padding(.vertical, 4)
                .replyBubble()
        }
    }

    /// The reply's prose, then one card per marker, in the order they appear.
    @ViewBuilder
    private func cardBubble(_ scan: CardScan) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !scan.prose.isEmpty {
                // The prose around the cards is prose: clamped like any other, and the card kinds
                // travel with it so a message that is *only* a small structured card is exempt.
                ClampedBody(TranscriptClamp.Body(text: scan.prose, cardKinds: scan.refs.map(\.kind)),
                            messageID: entry.id,
                            font: TypeScale.font(TypeScale.chatBody),
                            expandedReady: fullBlocks != nil,
                            onOpen: { openLongBody(scan.prose) },
                            whole: {
                                MobileMarkdownText(blocks: markdownCache.parse(markdownCache.sanitized(scan.prose)), rawText: scan.prose)
                                    .accessibilityLabel(scan.prose)
                            },
                            expanded: {
                                MobileMarkdownText(blocks: fullBlocks ?? [], rawText: scan.prose)
                            })
                    .padding(.vertical, 4)
                    .replyBubble()
            }
            // Offsets, not refs: two identical markers are still two cards.
            ForEach(Array(scan.refs.enumerated()), id: \.offset) { _, ref in
                cardView(ref)
            }
        }
    }

    @ViewBuilder
    private func cardView(_ ref: CardRef) -> some View {
        switch cardStates[ref.id] ?? .idle {
        case .loaded(let model):
            CardView(model: model, theme: cardTheme) { action in
                choose(action, ref: ref)
            }
            .cardColumn()
            .padding(.vertical, 2)
        case .unavailable:
            CardView(model: .unavailable(CardModel.unavailableMessage), theme: cardTheme)
                .cardColumn()
                .padding(.vertical, 2)
        case .idle, .loading:
            // Nothing while the read is in the air: the prose above is already the whole message,
            // and a flash of "Card not available" is a lie about a card that is on its way.
            EmptyView()
        }
    }

    private func loadCard(_ ref: CardRef) async {
        guard cardsActive, let session = app.model.selectedSessionID, cardStates[ref.id] == nil else { return }
        cardStates[ref.id] = .loading
        cardStates[ref.id] = await CardLoader.shared.load(ref,
                                                          session: session,
                                                          message: entry.messageID) { id, cardSession, message in
            try await app.model.fetchCard(id: id, session: cardSession, message: message)
        }
    }

    private func loadCards() async {
        for ref in cardScan.refs { await loadCard(ref) }
    }

    /// A tap answers the card: the tick is immediate and the rest lock, then the action's text goes
    /// out as the owner's next message through the composer's own send path.
    private func choose(_ action: Card.Action, ref: CardRef) {
        guard let session = app.model.selectedSessionID else { return }
        cardStates[ref.id] = CardLoader.shared.choose(action,
                                                     cardID: ref.id,
                                                     session: session,
                                                     message: entry.messageID)
        NotificationCenter.default.post(name: .genUICardSend, object: nil,
                                        userInfo: ["text": action.send, "silent": true, "bot": botID])
    }

    /// When it was sent, dim and small: something to check, not something to read.
    @ViewBuilder private var messageTime: some View {
        // A time under an empty row is just a lone line of grey digits — the "blank lines with
        // timestamps" that surviving tool-call hides left behind. Times belong to messages.
        if let at = entry.at, TranscriptVisibility.hasContent(entry) {
            Text(MessageTime.label(for: at))
                .font(.system(size: 10, design: .monospaced))
                .monospacedDigit()
                .foregroundStyle(Tokens.textMuted)
                .accessibilityLabel("Sent \(MessageTime.label(for: at))")
        }
    }

    /// A tool entry restored from the host's transcript projection.
    ///
    /// The projection carries one line — `bash · rsync … · 0.8s · exit 0` — so the name is
    /// the token before the first separator. Labelling every row "tool" (what this used to
    /// do) threw away the only identifying word the row has.
    private var toolResult: some View {
        let parsed = MobileToolRow.parse(entry.text)
        let detail = entry.tool
        // A projected row names its tool and ships the arguments (and, for the editing tools, the
        // result). Falling back to parsing the text line is only for rows that predate that
        // projection — those drew a card labelled "Tool" with nothing behind it.
        let name = detail?.name.isEmpty == false ? (detail?.name ?? parsed.name) : parsed.name
        // The headline comes from the call's arguments when the host kept them whole; its `context`
        // is a ~80-character preview that is often cut mid-object.
        let summary = ToolPayload.headline(raw: detail?.args)
            ?? ToolPayload.headline(raw: detail?.context)
            ?? parsed.summary
        return VStack(alignment: .leading, spacing: 4) {
            MobileToolRow(name: name,
                          summary: summary,
                          output: entry.tool?.detail,
                          isRunning: running.contains(entry.id),
                          durationMS: nil,
                          standaloneMenu: false,
                          messageID: entry.id)
                .cardColumn()

            // A tool that saved a picture names it in its result. The card keeps the result
            // verbatim and the picture is drawn under it in the one thumbnail shape: a tool row is
            // a bot's row too, and an image is an image on either.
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
        }
    }

    /// A system line: punctuation, usually — and on 2026-11-25 a whole delegation batch report,
    /// which is why it takes the clamp like any other body. It is plain text either way, so the
    /// expansion needs no parse and is ready the moment it is tapped.
    private var systemNote: some View {
        ClampedBody(TranscriptClamp.Body(text: entry.text),
                    messageID: entry.id,
                    alignment: .center,
                    font: TypeScale.font(TypeScale.sm),
                    color: Tokens.textTertiary,
                    lineSpacing: 0,
                    whole: {
                        Text(entry.text)
                            .font(TypeScale.font(TypeScale.sm))
                            .foregroundStyle(Tokens.textTertiary)
                            .multilineTextAlignment(.center)
                            .frame(maxWidth: .infinity)
                            .padding(.vertical, 2)
                    },
                    expanded: {
                        VStack(alignment: .center, spacing: 6) {
                            Text(entry.text)
                                .font(TypeScale.font(TypeScale.sm))
                                .foregroundStyle(Tokens.textTertiary)
                                .multilineTextAlignment(.center)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                                .frame(maxWidth: .infinity)
                        }
                        .padding(.vertical, 2)
                    })
    }
}

// MARK: - Tool card

/// One tool call, live or restored.
///
/// The name is always a real name: `tool.start`'s `name` for a live call, the projection's
/// leading token for a restored one. Output is drawn only when the caller supplies it
/// (a non-empty result), so the card never claims "No output." about
/// a tool it simply chose not to show. Long output scrolls inside the card rather than
/// pushing the answer off screen.
struct MobileToolRow: View {
    let name: String
    var summary: String? = nil
    var output: String? = nil
    var isRunning: Bool = false
    var durationMS: Int? = nil
    var standaloneMenu = true
    /// This row's message id: the tool body's clamp remembers an expansion by it, so a card the
    /// reader opened out stays open when the lazy stack rebuilds it.
    var messageID = ""

    @State private var expanded = false

    /// The text behind the disclosure: a stored JSON result unwrapped to the words inside it.
    ///
    /// Remembered, not re-read: this is the body's most expensive call and the body runs on every
    /// publish. Scrolling past a long log used to re-parse that whole result several times a frame.
    private var payload: ToolPayload.Info? { ToolPayload.remembered(output) }

    /// A command that exited non-zero is not a success, whatever the row's role says.
    private var failed: Bool { !isRunning && ToolPayload.rememberedFailure(output) }

    /// Never an empty box: the disclosure only exists when there is something behind it.
    private var shownOutput: String? {
        guard let output, !output.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else {
            return nil
        }
        if let body = payload?.body, !body.isEmpty { return body }
        return output
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            header

            if expanded, let shownOutput {
                Hairline()
                VStack(alignment: .leading, spacing: 6) {
                    // The output, clamped. A 400-line `read_file` result is four hundred rows of
                    // gutter and text laid out in one card; past fifty lines the rest waits behind
                    // the same button a long message has. The card's own disclosure still decides
                    // whether the body is drawn at all — this bounds what it costs when it is.
                    ClampedBody(TranscriptClamp.Body(text: shownOutput),
                                messageID: messageID.isEmpty ? name + ":output" : messageID + ":output",
                                font: Tokens.mono,
                                color: Tokens.textSecondary,
                                lineSpacing: 5,
                                whole: {
                                    ToolBodyView(text: shownOutput,
                                                 font: Tokens.mono,
                                                 color: Tokens.textSecondary,
                                                 gutterColor: Tokens.textMuted)
                                },
                                expanded: {
                                    ToolBodyView(text: shownOutput,
                                                 font: Tokens.mono,
                                                 color: Tokens.textSecondary,
                                                 gutterColor: Tokens.textMuted)
                                })

                    // Counts and sizes belong under the text, not inside it.
                    if let notes = payload?.notes, !notes.isEmpty {
                        Text(notes.joined(separator: " · "))
                            .font(.system(size: 10, design: .monospaced))
                            .foregroundStyle(Tokens.textMuted)
                    }
                }
                    .lineSpacing(5)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(10)
                    .background(
                        RoundedRectangle(cornerRadius: Tokens.radiusControl, style: .continuous)
                            .fill(Tokens.sheetInset)
                    )
                    .padding(10)
                    .transition(.opacity)
            }
        }
        .cardSurface()
        .animation(Motion.toolCard, value: expanded)
        .modifier(MobileStandaloneShareMenu(enabled: standaloneMenu,
                                            text: [name, summary, shownOutput].compactMap { $0 }.joined(separator: "\n")))
    }

    private var header: some View {
        Button {
            guard shownOutput != nil else { return }
            Haptics.selection()
            withAnimation(Motion.toolCard) { expanded.toggle() }
        } label: {
            HStack(spacing: 8) {
                statusGlyph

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

                // The one machine fact worth showing on a failed row: how it failed.
                if let code = payload?.exitCode, code != 0 {
                    Text("exit \(code)")
                        .font(.system(size: 10, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(Tokens.danger)
                        .fixedSize()
                }

                if let durationText {
                    Text(durationText)
                        .font(.system(size: 10, design: .monospaced))
                        .monospacedDigit()
                        .foregroundStyle(Tokens.textTertiary)
                        .fixedSize()
                }

                if shownOutput != nil {
                    DisclosureGlyph(expanded: expanded)
                }
            }
            .padding(.horizontal, 11)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(accessibilityText)
        .accessibilityHint(shownOutput == nil ? "" : (expanded ? "Collapse tool output" : "Expand tool output"))
        .duneFocusQuiet()
    }

    @ViewBuilder
    private var statusGlyph: some View {
        if isRunning {
            SpinningRing(color: Tokens.accent, size: 11, lineWidth: 1.5)
                .frame(width: 14, height: 14)
        } else {
            // Red for a row whose result says it failed: an exit status other than zero is the
            // one fact that must not be dressed as a success tick.
            ZStack {
                Circle().fill(failed ? Tokens.dangerSoft : Tokens.controlActive)
                Image(systemName: failed ? "xmark" : "checkmark")
                    .font(.system(size: 7.5, weight: .bold))
                    .foregroundStyle(failed ? Tokens.danger : Tokens.textMuted)
            }
            .frame(width: 14, height: 14)
        }
    }

    private var durationText: String? {
        guard let durationMS else { return nil }
        if durationMS < 1_000 { return "\(max(0, durationMS)) ms" }
        let seconds = Double(durationMS) / 1_000
        if seconds < 60 { return String(format: "%.1fs", seconds) }
        let whole = Int(seconds)
        let rest = whole % 60
        return rest == 0 ? "\(whole / 60)m" : "\(whole / 60)m \(rest)s"
    }

    private var accessibilityText: String {
        var parts = ["Tool", name, isRunning ? "running" : "done"]
        if let summary, !summary.isEmpty { parts.append(summary) }
        if let durationText { parts.append(durationText) }
        return parts.joined(separator: ", ")
    }

    // MARK: Parsing a restored row

    /// `bash · rsync -a ~/vault/ · 0.8s · exit 0` → (`bash`, `rsync -a ~/vault/ · 0.8s · exit 0`).
    ///
    /// A name is a single token; anything with a space in it is prose and stays in the
    /// summary, so a projection line that carries no name is labelled "Tool" rather than
    /// slicing a sentence in half.
    static func parse(_ text: String) -> (name: String, summary: String?) {
        let parts = text.components(separatedBy: " · ")
        let head = (parts.first ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
        let isName = !head.isEmpty
            && head.count <= 32
            && !head.contains(" ")
            && !head.contains("\n")

        guard isName else {
            let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
            return ("Tool", trimmed.isEmpty ? nil : trimmed)
        }

        let rest = parts.dropFirst().joined(separator: " · ")
        return (head, rest.isEmpty ? nil : rest)
    }
}

// MARK: - Reasoning

/// The model's thinking, as a secondary block.
///
/// Collapsed by default and recessed behind the answer: reasoning is context for why the
/// reply says what it says, not the reply itself. It only exists when the host streamed
/// `thinking.delta` text *and* the user asked for it in Settings.
struct MobileReasoningBlock: View {
    let text: String
    var standaloneMenu = true
    /// The user's preference (Settings ▸ Chat): open on arrival rather than on a tap.
    var startsExpanded = false
    /// This row's message id, so a reasoning body over fifty lines can be opened out and stay open.
    var messageID = ""

    @State private var expanded: Bool

    init(text: String, standaloneMenu: Bool = true, startsExpanded: Bool = true, messageID: String = "") {
        self.text = text
        self.standaloneMenu = standaloneMenu
        self.startsExpanded = startsExpanded
        self.messageID = messageID
        _expanded = State(initialValue: startsExpanded)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                Haptics.selection()
                withAnimation(Motion.toolCard) { expanded.toggle() }
            } label: {
                HStack(spacing: 5) {
                    Text("Thought")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)

                    Image(systemName: expanded ? "chevron.down" : "chevron.right")
                        .font(.system(size: 8, weight: .medium))
                        .foregroundStyle(Tokens.textTertiary)

                    Spacer(minLength: 0)
                }
                .padding(.vertical, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Thought")
            .accessibilityHint(expanded ? "Collapse thought" : "Expand thought")
            .duneFocusQuiet()

            if expanded {
                // Reasoning can be as long as the answer, and it is a body like any other: past
                // fifty lines the tail waits behind the same button.
                ClampedBody(TranscriptClamp.Body(text: text),
                            messageID: messageID.isEmpty ? "reasoning" : messageID + ":reasoning",
                            font: TypeScale.font(TypeScale.sm),
                            color: Tokens.textMuted,
                            lineSpacing: 3,
                            whole: {
                                Text(text)
                                    .font(TypeScale.font(TypeScale.sm))
                                    .italic()
                                    .foregroundStyle(Tokens.textMuted)
                                    .lineSpacing(3)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            },
                            expanded: {
                                Text(text)
                                    .font(TypeScale.font(TypeScale.sm))
                                    .italic()
                                    .foregroundStyle(Tokens.textMuted)
                                    .lineSpacing(3)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            })
                    .padding(.bottom, 8)
                    .transition(.opacity)
            }
        }
        .animation(Motion.toolCard, value: expanded)
        .modifier(MobileStandaloneShareMenu(enabled: standaloneMenu, text: text))
    }
}

/// Live cards are not transcript rows, so give them their own share menu.
private struct MobileStandaloneShareMenu: ViewModifier {
    let enabled: Bool
    let text: String

    @ViewBuilder
    func body(content: Content) -> some View {
        if enabled {
            content.contextMenu {
                ShareLink(item: text) {
                    Label("Share", systemImage: "square.and.arrow.up")
                }
            }
        } else {
            content
        }
    }
}

// MARK: - Empty state

/// An empty conversation is a prompt, not an apology.
/// Preview fixture only: the empty chat itself is `ConversationScreen.blankState`, which fills the
/// viewport. This stays small so the transcript previews below have something to stand in for it.
struct MobileTranscriptEmpty: View {
    let title: String

    var body: some View {
        VStack(spacing: 12) {
            Avatar(title, size: .hero, presence: .idle)
            Text(title)
                .font(TypeScale.font(TypeScale.xl, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .multilineTextAlignment(.center)
            Text("Ask anything.")
                .font(TypeScale.font(TypeScale.lg))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity)
        .padding(.horizontal, 28)
        .padding(.vertical, 40)
    }
}

// MARK: - Previews

#if DEBUG
#Preview("Transcript rows") {
    ScrollView {
        VStack(alignment: .leading, spacing: 18) {
            MobileTranscriptRow(entry: TranscriptEntry(id: "1",
                                                       role: .user,
                                                       text: "Back up the vault, then re-sync the docs tree."))
            MobileTranscriptRow(entry: TranscriptEntry(id: "2",
                                                       role: .assistant,
                                                       text: "Snapshotting the vault first.\n\n- `restic backup ~/vault`\n- then a **dry-run** diff of `docs/`"))
            MobileTranscriptRow(entry: TranscriptEntry(id: "3",
                                                       role: .tool,
                                                       text: "bash · rsync -a ~/vault/ ~/backup/vault/ · 0.8s · exit 0"))
            MobileTranscriptRow(entry: TranscriptEntry(id: "4",
                                                       role: .system,
                                                       text: "Session resumed from history."))
        }
        .padding(16)
    }
    .background(Tokens.canvas)
    .environmentObject(AppEnvironment.preview())
    .preferredColorScheme(.dark)
}
#endif

#if DEBUG
#Preview("Tool + reasoning") {
    ScrollView {
        VStack(alignment: .leading, spacing: 14) {
            MobileReasoningBlock(text: "The vault is large; a dry-run first keeps the diff small. Then rsync with --delete only after the diff is reviewed.")
            MobileToolRow(name: "read_file",
                          summary: "Sources/DuneKit/ClientModels.swift",
                          output: "public struct Bot: Identifiable, Hashable, Sendable { … }",
                          durationMS: 240)
            MobileToolRow(name: "bash",
                          summary: "swift build",
                          isRunning: true)
        }
        .padding(16)
    }
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif

#if DEBUG
#Preview("Empty conversation") {
    MobileTranscriptEmpty(title: "Assistant")
        .frame(maxHeight: .infinity)
        .background(Tokens.canvas)
        .preferredColorScheme(.dark)
}
#endif

/// Where a message row sits, in screen coordinates.
private struct RowFrameKey: PreferenceKey {
    static var defaultValue: CGRect = .zero
    static func reduce(value: inout CGRect, nextValue: () -> CGRect) {
        let next = nextValue()
        if next != .zero { value = next }
    }
}
