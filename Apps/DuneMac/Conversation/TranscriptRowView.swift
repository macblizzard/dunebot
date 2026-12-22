import AppKit
import DuneKit
import DuneRender
import DuneUI
import DuneA2UI
import DuneCards
import SwiftUI

/// One transcript entry, drawn by role.
///
/// The roles are deliberately *not* the same shape: a user turn is a right-aligned bubble
/// you wrote, an assistant turn is a document you read, a tool line is a card, and a system
/// line is punctuation. Colour alone never carries the difference — the alignment and the
/// surface do.
struct TranscriptRowView: View {
    let entry: TranscriptEntry
    var host: String = ""
    var bot: String = ""
    var session: String? = nil
    /// The selected bot's colour, for the user's own bubble. Passed in rather than looked up: a row
    /// inside a lazy stack must not reach for a store, and the pane already has the face.
    var userBubbleTint: Color = Tokens.control
    /// The host's stored faces, by bot id. A bot-to-bot message is drawn in its *sender's* colour,
    /// and this map plus the environment's avatars is what knows it; passed in for the same reason
    /// `userBubbleTint` is.
    var faces: [String: BotFaceChoice] = [:]
    /// "Select Text" is presented by `TranscriptScroll`: a row inside a `LazyVStack` is torn down
    /// when it scrolls out, and a sheet it owns goes with it. The row asks; the transcript shows.
    var onSelectText: (String) -> Void = { _ in }
    /// Replying needs the model (it holds the reply target), and a row is torn down as it scrolls,
    /// so the transcript owns that decision and the row only asks.
    var onReply: ((TranscriptEntry) -> Void)? = nil
    /// Quote this message into the composer (whole message; select-text has its own panel).
    var onQuote: ((TranscriptEntry) -> Void)? = nil
    /// "Edit and resend" and "Delete", both run by the model — it holds the confirmation, the host
    /// call and the re-resume, and a row inside a `LazyVStack` is torn down as it scrolls, so it
    /// cannot own any of that. Same reason `onReply` is a closure.
    var onEditAndResend: ((TranscriptEntry) -> Void)? = nil
    var onDelete: ((TranscriptEntry) -> Void)? = nil
    /// Whether a turn is answering in this conversation.
    ///
    /// Both destructive verbs are withheld while one is. A message that is still being written is not
    /// a message to retire, and the host would refuse it anyway (409) — but a verb that can only fail
    /// is not worth showing. It is also why Delete can never appear on the streaming bubble: that
    /// bubble is not a row at all, so it has no menu to carry it.
    var turnRunning: Bool = false
    /// The reader's preference for Thought blocks: open on arrival unless they collapsed it.
    var reasoningExpanded: Bool = true
    /// The attribution line on a bot-to-bot message asks the transcript to open the pair's exchange
    /// (the sheet lives there: a row is torn down as it scrolls and a sheet it owns goes with it).
    var onOpenPair: ((String) -> Void)? = nil
    /// Where a native card is read from (`GET /v1/cards/{id}`). A closure, not the model: a row in
    /// a lazy stack must not reach for a store, and the pane already holds the connection. The
    /// third argument is this row's message id — the host snapshots a card per message.
    var fetchCard: ((String, SessionID, String) async throws -> CardFetch)? = nil
    /// Where a named file's bytes come from: a cached file, or the host over the device bearer.
    /// A closure for the same reason `fetchCard` is one — a row in a lazy stack must not reach for
    /// a store, and the pane already holds the connection.
    var openAttachmentFile: (@MainActor (AttachmentLocation) async throws -> URL)? = nil
    /// The emoji on this message, and the way to change it — `AppModel`'s map, reached through the
    /// transcript rather than by handing a row the whole app. Both are closures for the same reason
    /// `fetchCard` is: a row inside a `LazyVStack` is torn down and rebuilt as it scrolls.
    ///
    /// The host owns reactions now (`/v1/reactions`), so this is one conversation's shared state
    /// rather than this device's private copy — which is what makes a reaction set on the phone
    /// appear here, live, on `GET /v1/bots/{bot}/events`.
    ///
    /// Both take the **message half** of the key (`row:41` / `live:r3`), not a whole
    /// `ReactionKey`: the host, bot and session are the model's business, and one place that builds
    /// the composite is what keeps the Mac and the phone agreeing about which message a reaction
    /// belongs to.
    var reaction: (String) -> String? = { _ in nil }
    var onReact: (String, String?) -> Void = { _, _ in }
    @State private var showingReactions = false
    @State private var reasoningOpen = true
    /// The row's handle on the AppKit view that owns this message's menu.
    ///
    /// The menu itself is raised by a right-click (or ctrl-click) anywhere in the row — the row has
    /// no `⋯` any more (asked for 2026-11-26: the right-click menu is the row's menu). The anchor
    /// still exists because the keyboard's door is now the menu bar's *Message Actions…* (⌘⇧M),
    /// which asks the directory for the focused row's anchor and presents this same `NSMenu`.
    @State private var menuAnchor = MessageMenuAnchor()
    /// The window's one voice. `@ObservedObject` so the row repaints the moment another message
    /// takes the speaker away from it.
    @ObservedObject private var speech = SpeechReader.shared
    @State private var isHovered = false
    @State private var commentaryExpanded = false
    /// Which glyph the pointer is over. One shared flag lit every button at once, which read as a
    /// selection rather than a hover.
    @State private var hoveredAction: String?
    /// The attachment whose viewer is open. Held here rather than in the transcript so a scroll
    /// cannot take the sheet's data away with it.
    /// Every picture this message carries, and which one was clicked — `ImageViewer` pages through
    /// the rest, so a message with three screenshots no longer means closing and reopening.
    @State private var viewingImage: ViewedGallery?
    /// What the marker parser found and what each card's read came back as, keyed by card id.
    ///
    /// Held here rather than in `CardLoader` because this is what makes the row repaint: the
    /// loader is the shared, fetch-once cache, and a row is torn down long before the cache is.
    @State private var cardStates: [String: CardLoader.State] = [:]
    /// One file fetch per row: a PDF is downloaded once even with two rows naming it, and the
    /// "not there yet" state survives a re-render.
    @StateObject private var attachments = AttachmentOpenCoordinator()
    /// The host's `@image:` / `@file:` references for this row, resolved once per row off the main
    /// actor — a body pass happens 25 times a second while a turn streams, and a parse has no
    /// business in one.
    ///
    /// **Any role may carry them.** A picture is not a user-only shape: the engine writes the same
    /// `@image:` line into a reply, and a bot that saved a screenshot links it from its words. The
    /// parse does not ask whose row it is, and neither does the renderer.
    @State private var resolvedAttachments: [MessageAttachment] = []
    /// A bot's reply as drawing needs it: the words with its references and file links taken out,
    /// and the pictures it named. `nil` for a row that named none — and for the owner's rows, whose
    /// prose is their own words and whose pictures are the `@image:` lines above.
    @State private var replyScan: MessageAttachmentScan?
    /// What the host stores for each bot's face, injected once at the app's root. Read here only for
    /// a bot-to-bot message's sender, whose bubble is drawn in that bot's colour.
    @Environment(\.botAvatars) private var avatarLibrary

    /// The pictures a message carried, ready for `ImageViewer`, and where the viewer opens.
    struct ViewedGallery: Identifiable {
        let id = UUID()
        let items: [ImageViewer.Item]
        let startIndex: Int
    }

    /// This message's identity for a reaction: the message half of the key, from the one rule both
    /// apps share (`ReactionKey.message`). `nil` for a row with no conversation to belong to.
    private var reactionMessage: String? {
        guard session != nil else { return nil }
        return ReactionKey.message(rowID: entry.rowID, entryID: entry.id)
    }

    /// The emoji this message wears, from the conversation's shared state.
    private var currentReaction: String? {
        guard let message = reactionMessage else { return nil }
        return reaction(message)
    }

    /// One emoji per message: picking the emoji already there removes it, exactly as before — only
    /// the storage changed (the host, not `@AppStorage`).
    private func toggleReaction(_ emoji: String) {
        guard let message = reactionMessage else { return }
        onReact(message, currentReaction == emoji ? nil : emoji)
    }

    var body: some View {
        VStack(alignment: entry.role == .user ? .trailing : .leading, spacing: 4) {
            // The menu is an `NSMenu` the row presents itself. `.contextMenu` drew every row
            // without its glyph on the Mac (SwiftUI's menu on macOS does not carry a `Label`'s
            // image into its items), so the rows — the same `MessageMenuItem` descriptions the
            // phone draws — go to AppKit, where `NSMenuItem.image` is the documented glyph and
            // nothing downstream can drop it. The overlay is not a hit target: right-click is
            // taken from the window's event stream, so selection and the glyphs still work.
            content
                .overlay { MessageContextMenu(items: menuItems, anchor: menuAnchor) }
                .task(id: entry.id) { await resolveReferencedAttachments() }
                .onAppear {
                    wireAttachmentOpener()
                    // The row's menu becomes reachable from the menu bar (⌘⇧M) for as long as the
                    // row is built. Registered by entry id: the command names a row, and this is
                    // the only place a row's own `NSMenu` can be raised from outside it.
                    MessageMenuDirectory.shared.register(menuAnchor, for: entry.id)
                }
                .onDisappear { MessageMenuDirectory.shared.unregister(entry.id) }
            if let emoji = currentReaction {
                Button(emoji) { toggleReaction(emoji) }
                    .help("Remove your \(ReactionEmoji.name(emoji)) reaction")
                    .accessibilityLabel("Remove \(ReactionEmoji.name(emoji)) reaction")
                    .duneFocusQuiet()
            }
        }
        // The viewer belongs to the *row*, not to the owner's bubble: a picture a bot sent opens
        // the same viewer its own pictures do (asked for 2026-11-29), and a sheet owned by one role
        // could never be presented from another.
        .sheet(item: $viewingImage) { gallery in
            ImageViewer(items: gallery.items,
                        startIndex: gallery.startIndex,
                        canExport: false) { viewingImage = nil }
                .frame(minWidth: 640, minHeight: 460)
                .duneSheetChrome()
        }
    }

    /// This message's menu, as data: the same rows in the same order (five on a turn that can carry
    /// all of them, the two every role has otherwise), described by the shared `MessageMenuItem`
    /// constructors the phone's `MessageMenuRow` draws — so neither shell spells a verb of its own
    /// and the two menus cannot drift apart.
    ///
    /// Rows that depend on this row's state keep their conditions: the speaker's row swaps title
    /// and glyph with the turn, the reaction row exists only when the message can carry one, and
    /// both run the same verbs they always did (the reaction row opens the popover; it does not
    /// react).
    private var menuItems: [MessageMenuItem] {
        var rows: [MessageMenuItem] = []
        if entry.role == .user || entry.role == .assistant {
            rows.append(.selectText { onSelectText(entry.text) })
            rows.append(.readAloud(isSpeaking: isSpeaking) {
                speech.toggle(id: entry.id, text: entry.text)
            })
            if let onQuote {
                rows.append(.quote { onQuote(entry) })
            }
            if reactionMessage != nil {
                rows.append(.addReaction { showingReactions = true })
            }
        }
        rows.append(.share(entry.text))
        rows.append(.copyMessage {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(entry.text, forType: .string)
        })
        // The owner's own words can be rewritten; a message another bot sent arrives as a user row
        // but is not this owner's to rewrite, so it is excluded by the same label test that draws it
        // with the sender's face. `turnRunning` withholds both while a turn is answering, and a row
        // with no durable id (a message still on its way) has nothing for the host to address.
        let ownerTyped = entry.role == .user && entry.botMessage == nil
            && BotMessageLabel.parse(entry.text) == nil
        if ownerTyped, !turnRunning, entry.rowID != nil, let onEditAndResend {
            rows.append(.editAndResend { onEditAndResend(entry) })
        }
        if !turnRunning, entry.rowID != nil, let onDelete {
            rows.append(.deleteMessage { onDelete(entry) })
        }
        return rows
    }

    @ViewBuilder private var content: some View {
        // A row the host stored as one bot addressing another comes with its participants — the same
        // exchange is drawn in both chats, with the other bot's face and the direction it travelled.
        // It is checked before the role because an outgoing row is an `assistant` row (the sender's
        // own words) and would otherwise be drawn as this bot's answer.
        if let bot = entry.botMessage {
            botMessageRow(bot.label)
        } else {
            switch entry.role {
            case .user:
                // Written by another bot (it arrives in this bot's conversation as a user row): it gets
                // the sender's name over the words instead of the owner's bubble (asked for 2026-11-15).
                if let label = BotMessageLabel.parse(entry.text) {
                    botMessageRow(label)
                } else {
                    userRow
                }
            case .assistant:
                assistantRow
            case .tool:
                toolRow
            case .reasoning:
                reasoningRow
            case .system:
                systemRow
            }
        }
    }

    // MARK: A message from another bot

    /// `Message from <face> Cody` over the words. Left-aligned on purpose: it is not the owner's
    /// message, and the right edge is what says "you wrote this" everywhere else in the app.
    ///
    /// The shared row (`DuneUI.BotMessageRow`) draws the face, the names, the direction and the
    /// reply; the body is this shell's own markdown view, clamped and expandable as every long
    /// message here is.
    @ViewBuilder
    private func botMessageRow(_ label: BotMessageLabel) -> some View {
        // The *other* bot: the sender on the receiver's chat, the target on the sender's. A row that
        // drew its own bot's face on the outgoing side would read as the owner's message.
        let peer = label.peerProfile ?? label.senderProfile
        BotMessageRow(
            label: label,
            peer: peer,
            face: peer.flatMap { faces[$0] },
            identity: bot,
            avatarSize: Geometry.rosterAvatarCompact,
            showsDisclosure: false,
            animates: false,
            onOpenPair: { profile in if let profile { onOpenPair?(profile) } },
            words: AnyView(
                ClampedBody(TranscriptClamp.Body(text: label.body),
                            messageID: entry.id,
                            font: TypeScale.font(TypeScale.chatBody),
                            expandedReady: fullBody != nil,
                            onOpen: { openLongBody(label.body) },
                            whole: {
                                MarkdownTextView(text: label.body, metrics: .macOSScaled)
                                    .environment(\.markdownBlockIdentifierPrefix,
                                                 "transcriptReply-\(entry.id)")
                            },
                            expanded: { expandedBody })
            ),
            reply: replyBody(of: label)
        )
    }

    /// The answer under the sender's copy of an exchange, rendered exactly as the words above it.
    private func replyBody(of label: BotMessageLabel) -> AnyView? {
        guard let reply = label.reply,
              !reply.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return nil }
        return AnyView(MarkdownTextView(text: reply, metrics: .macOSScaled)
            .environment(\.markdownBlockIdentifierPrefix, "transcriptReply-\(entry.id)-reply"))
    }

    // MARK: User

    private var userRow: some View {
        HStack(spacing: 0) {
            Spacer(minLength: Geometry.conversationMeasure * 0.18)

            VStack(alignment: .trailing, spacing: 6) {
                // What came with the words, in the one order that matters: bytes this device holds
                // draw themselves, and a reference the host holds is resolved through the route that
                // serves it. A file that is not a picture gets a row instead of a thumbnail: its
                // type's symbol, its name, its size, and a press that opens it.
                //
                // This split is the whole cross-device fix. A photograph sent from the phone is not
                // in this Mac's caches — only `@image:/…/upload_x.jpg` is — so before this the row
                // had nothing to draw and the chat looked like the attachment never travelled.
                if !entry.attachments.isEmpty {
                    VStack(alignment: .trailing, spacing: 6) {
                        if !viewablePictures.isEmpty {
                            HStack(spacing: 6) {
                                ForEach(viewablePictures) { attachment in
                                    // Decoded once per attachment and downsampled, not once per
                                    // body pass: this row is rebuilt about 25 times a second while
                                    // a turn streams, and a full-size decode per pass pinned the
                                    // main thread (sampled 2026-12-07).
                                    if let data = attachment.imageData,
                                       let picture = AttachmentThumbnailImages.image(
                                           id: attachment.id,
                                           data: data,
                                           maxPixel: Int(AttachmentThumbnailMetrics.side * 3)) {
                                        imageThumbnail(attachment, picture: picture)
                                    }
                                }
                            }
                        }
                        ForEach(entry.attachments.filter { !$0.isImage }) { attachment in
                            sentFileRow(attachment)
                        }
                    }
                } else if !resolvedAttachments.isEmpty {
                    // The closures call this row's own methods: an escaping closure may not reach
                    // a view's properties without `self.`, and a method is also where the two verbs
                    // are documented.
                    ReferenceAttachmentsView(
                        // Memory only: a disk read here would be one in a body pass. `loadReference`
                        // does the disk (and the host) off the main actor and fills that cache.
                        attachments: resolvedAttachments,
                        profile: bot,
                        // Same key the reader (and the upload path) store under: profile + reference,
                        // never the bare name — two profiles may hold the same file name.
                        cachedBytes: { reference in
                            AttachmentByteCache.data(for: reference.cacheKey(profile: bot))
                        },
                        load: loadReference,
                        onOpenImage: showPicture,
                        onOpenFile: showFile)
                        .frame(maxWidth: .infinity, alignment: .trailing)
                }

                if !entry.displayText.isEmpty {
                // The owner's own words: plain text, and past fifty lines the same clamp a reply
                // gets. Opening needs no parse — there is no markdown in a message you typed.
                ClampedBody(TranscriptClamp.Body(text: entry.displayText),
                            messageID: entry.id,
                            alignment: .leading,
                            font: TypeScale.font(TypeScale.chatBody),
                            lineSpacing: TypeScale.chatLineSpacing,
                            whole: {
                                Text(entry.displayText)
                                    .font(TypeScale.font(TypeScale.chatBody))
                                    // The same leading the assistant's prose gets: one table for chat text.
                                    .lineSpacing(TypeScale.chatLineSpacing)
                                    .foregroundStyle(Tokens.textPrimary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                            },
                            expanded: {
                                Text(entry.displayText)
                                    .font(TypeScale.font(TypeScale.chatBody))
                                    .lineSpacing(TypeScale.chatLineSpacing)
                                    .foregroundStyle(Tokens.textPrimary)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                            })
                .padding(.horizontal, Geometry.bubblePaddingH)
                .padding(.vertical, Geometry.bubblePaddingV)
                // The bot's own colour, at the opacity a bubble can carry behind body text, with
                // a border in the same colour: the one place in the transcript that says *which*
                // bot you are talking to without a label.
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusBubble, style: .continuous)
                        .fill(userBubbleTint.opacity(0.16))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: Tokens.radiusBubble, style: .continuous)
                        .strokeBorder(userBubbleTint.opacity(0.45), lineWidth: 1)
                )
                .accessibilityLabel("You said: \(entry.displayText)")
                }

                HStack(spacing: 8) {
                    messageTime
                    // Your own messages get the same three glyphs: copying what you wrote and
                    // answering it are not assistant-only acts.
                    messageActions
                        .opacity(isHovered ? 1 : 0.8)
                }
            }
            .onHover { isHovered = $0 }
            .animation(.easeOut(duration: 0.12), value: isHovered)
        }
    }

    /// When a message was sent, quiet enough to ignore until it is looked for.
    @ViewBuilder private var messageTime: some View {
        // Times belong to messages: a row with no words and no pictures is a tool-call banner, and
        // its time is what was left showing after the cards were hidden.
        if let at = entry.at, TranscriptVisibility.hasContent(entry) {
            Text(MessageTime.label(for: at))
                .font(.system(size: 10, design: .monospaced))
                .monospacedDigit()
                .foregroundStyle(Tokens.textMuted)
                .accessibilityLabel("Sent \(MessageTime.label(for: at))")
        }
    }

    /// The pictures that went with the words, each of them a door to the viewer.
    ///
    /// A thumbnail is a promise that the picture is here: clicking it opens `ImageViewer` rather than
    /// doing nothing, and the corner glyph says so before the cursor tries. Clicking one of several
    /// opens the viewer on that one, with the others a keystroke away.
    ///
    /// The drawing itself is `AttachmentPictureThumbnail` — the same box, radius and glyph a picture
    /// that arrived as a *reference* (from the other device, or from a bot) is drawn in.
    private func imageThumbnail(_ attachment: SentAttachment, picture: Image) -> some View {
        Button {
            openImage(attachment)
        } label: {
            AttachmentPictureThumbnail(image: picture,
                                       name: attachment.name,
                                       glyphOpacity: isHovered
                                           ? 1
                                           : AttachmentThumbnailMetrics.glyphOpacityAtRest)
        }
        .buttonStyle(.plain)
        .help("Open \(attachment.name)")
        .accessibilityLabel("Attached image \(attachment.name)")
        .accessibilityHint("Opens the image")
        .duneFocusQuiet()
    }

    /// The files this row names, parsed off the main actor and once per row.
    ///
    /// `entry.attachments` is what *this* device sent and still holds; everything here is what the
    /// host holds and the row only names — the owner's `@image:`/`@file:` lines, and, for a bot,
    /// those *and* the pictures its own links point at. The role decides which shapes a row can
    /// carry, never whether it is allowed to carry one: an image is an image before it is a reply.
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

    /// One attachment's bytes: the caches, then the host, through the route that resolves a
    /// reference inside this bot's profile.
    private func loadReference(_ reference: MessageAttachment) async throws -> Data {
        try await AttachmentReferenceReader.bytes(for: reference, profile: bot) { location in
            guard let open = openAttachmentFile else {
                throw AttachmentFetchError.notConfigured
            }
            return try await open(location)
        }
    }

    /// A picture the host had: the same viewer the row's own pictures open, on that one picture.
    private func showPicture(_ reference: MessageAttachment, data: Data) {
        viewingImage = ViewedGallery(items: [ImageViewer.Item(data: data, name: reference.name)],
                                     startIndex: 0)
    }

    /// A file the host had: Quick Look, which is what every other file row on this Mac opens with.
    private func showFile(_: MessageAttachment, url: URL) {
        MacAttachmentQuickLook.shared.show(url)
    }

    /// Pictures the row remembers, in the order they were attached.
    private var bubbleAttachments: [SentAttachment] { entry.attachments }

    /// The pictures of this message the row can actually draw, in the order they were attached.
    private var viewablePictures: [SentAttachment] {
        bubbleAttachments.filter { $0.isImage && $0.imageData != nil }
    }

    /// Open the viewer on this picture, with the rest of the message's pictures behind it.
    private func openImage(_ attachment: SentAttachment) {
        let pictures = viewablePictures
        let start = pictures.firstIndex { $0.id == attachment.id } ?? 0
        viewingImage = ViewedGallery(items: pictures.compactMap { picture in
            picture.imageData.map { ImageViewer.Item(data: $0, name: picture.name) }
        }, startIndex: start)
    }

    // MARK: Files

    /// One file the person sent: named, typed, sized, and openable.
    ///
    /// Only pictures are cached at send time, so a PDF or a spreadsheet is fetched back through the
    /// host when it is pressed — `/v1/attachments/{profile}/{name}`, the route the pictures already
    /// use — and then shown in Quick Look.
    @ViewBuilder
    private func sentFileRow(_ attachment: SentAttachment) -> some View {
        let location = AttachmentLocation.uploaded(profile: bot, name: attachment.name)
        let coordinator = attachments
        AttachmentFileRow(name: attachment.name,
                          kind: location.kind,
                          size: attachment.size ?? AttachmentFileCache.cachedSize(for: location),
                          status: coordinator.status(for: location),
                          onOpen: { coordinator.open(location) },
                          onRetry: { coordinator.open(location) })
            .frame(maxWidth: 320)
    }

    /// The files a bot's reply linked that are not pictures, each drawn as a row.
    ///
    /// A picture is not one of these: it is a *thumbnail*, drawn by `ReferenceAttachmentsView` in
    /// the same shape the owner's own pictures take. This function is the doc half — the type's
    /// symbol, the file's name, its size, a press that opens it — and a doc is all it ever gets.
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
                        .frame(maxWidth: 340)
                }
            }
            .padding(.top, 2)
        }
    }

    /// Hands the row's fetch and the platform viewer to the one coordinator it shares.
    private func wireAttachmentOpener() {
        attachments.loader = openAttachmentFile
        attachments.present = { url in
            MacAttachmentQuickLook.shared.show(url)
        }
    }

    // MARK: Assistant

    /// One long body's blocks, compiled for drawing.
    ///
    /// `IncrementalMarkdown.parse` and `BlockText.attributed` are both pure and `Block` and
    /// `AttributedString` are `Sendable`, so the whole message a reader asked for is built **off**
    /// the main actor: opening a wall of text must not be the freeze the collapse just removed. The
    /// answer is this row's own `@State`, so no other row re-renders when it lands.
    @State private var fullBody: [(block: Block, text: AttributedString)]?

    /// Parse one opened body, once. `fullBody == nil` is the guard, so a row redrawn by the lazy
    /// stack after a scroll does not re-parse a message whose blocks are already here.
    private func openLongBody(_ text: String) {
        Task { await parseLongBody(text) }
    }

    private func parseLongBody(_ text: String) async {
        guard fullBody == nil else { return }
        let compiled = await Task.detached(priority: .userInitiated) {
            IncrementalMarkdown.parse(text).map { block in
                (block: block, text: BlockText.attributed(for: block))
            }
        }.value
        fullBody = compiled
    }

    /// The opened body, drawn block for block exactly as a finished reply is.
    ///
    /// Nothing when the parse has not landed: the shared view keeps the preview on screen until
    /// `expandedReady` says the blocks are here, so this is never the only thing a row draws.
    @ViewBuilder
    private var expandedBody: some View {
        if let fullBody {
            VStack(alignment: .leading, spacing: 8) {
                ForEach(Array(fullBody.enumerated()), id: \.offset) { _, pair in
                    MacBlockView(block: pair.block, attributed: pair.text, metrics: .macOSScaled)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    /// Every A2UI surface this reply carries, in order. Parsed once per body evaluation.
    private var surfacePayloads: [A2UISurfacePayload] { A2UIMarker.surfaces(in: entry.text) }

    /// Every native card marker this reply carries, and the prose with those lines taken out.
    ///
    /// The parser runs before the genui check below, which is the whole order: a reply may carry a
    /// card, a `::blocks` board or neither, and only the card path knows how to strip its own lines.
    private var cardScan: CardScan { CardMarker.scan(WorkspaceLinkScan.scan(entry.text).prose) }

    /// `cards.enabled`, read per body pass. Off is the old behaviour — the marker line stays as
    /// text, nothing is stripped and nothing is fetched (the rollback switch is `defaults write`).
    private var cardsEnabled: Bool { CardsSettings.isEnabled }

    /// Whether this row can actually draw: the flag on, and a session to resolve the files in.
    /// Without a session the marker would be stripped and nothing could replace it, so the line
    /// stays as text instead.
    private var cardsActive: Bool { cardsEnabled && !(session ?? "").isEmpty }

    /// The app's palette, handed to the card renderer. `DuneCards` never imports `DuneUI`:
    /// the values are mapped here, where both modules already are.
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

    /// Changes when the set of cards (or the session they belong to) does, so a finished turn —
    /// whose markers arrive last — is the moment the reads are asked for. Never a timer: P1 does
    /// not poll.
    private var cardTaskKey: String {
        guard cardsActive else { return "" }
        return ([session ?? ""] + cardScan.refs.map(\.id)).joined(separator: "\u{1F}")
    }

    private var assistantRow: some View {
        // A bot-made file arrives as a link to the workspace route. It is taken out of the prose
        // and drawn as a row, exactly like a file the person attached; with no link the reply is
        // `entry.text` untouched.
        //
        // A picture the bot *sends* arrives the same way — as that link, or as an `@image:` line —
        // and `replyScan` is where the references were taken out of the words (once, off the body).
        // Either way the pictures end up in `resolvedAttachments` and are drawn by the one renderer
        // the owner's own pictures use, so a bot's image is a thumbnail here exactly as it is on a
        // row the person wrote.
        let files = replyScan.map { scan in
            WorkspaceLinkScan(prose: scan.body, links: WorkspaceLinkScan.scan(entry.text).links)
        } ?? WorkspaceLinkScan.scan(entry.text)
        let content = VStack(alignment: .leading, spacing: 6) {
            // An A2UI surface arrives as one `::a2ui{…}` line: the compiled, validated wire JSON
            // the plugin produced. The prose around it is the reply; the surfaces are drawn in its
            // place, in order. Turning `a2ui.surfaces.disabled` on falls through to `::blocks`.
            if A2UISurfaceSettings.isEnabled, !surfacePayloads.isEmpty {
                let prose = A2UIMarker.textWithoutMarkers(files.prose)
                if !prose.isEmpty {
                    ClampedBody(TranscriptClamp.Body(text: prose),
                                messageID: entry.id,
                                font: TypeScale.font(TypeScale.chatBody),
                                expandedReady: fullBody != nil,
                                onOpen: { openLongBody(prose) },
                                whole: {
                                    MarkdownTextView(text: prose)
                                        .environment(\.markdownBlockIdentifierPrefix,
                                                     "transcriptReply-\(entry.id)")
                                        .accessibilityElement(children: .contain)
                                        .accessibilityLabel("Dunebot said: \(prose)")
                                },
                                expanded: { expandedBody })
                }
                // Every surface, not just the first: a reply that compares three cards is one
                // reply, and dropping all but the first made the rest vanish with their markers.
                ForEach(Array(surfacePayloads.enumerated()), id: \.offset) { _, payload in
                    A2UISurfaceView(payload: payload)
                        .cardColumn()
                        .padding(.vertical, 2)
                }
            } else if cardsActive, !cardScan.refs.isEmpty {
                // A `::card{…}` line is a reference, not prose: the line is taken out and the card
                // is drawn under the words. A card that cannot be read says so and leaves the prose
                // exactly as the bot wrote it.
                cardBubble(cardScan)
            } else if let boardID = GenUITag.boardID(in: files.prose) {
                // A `::blocks{id="…"}` line is not prose: the plugin's board is drawn in its place, and
                // the directive itself must never be read as text.
                let prose = GenUITag.textWithoutTags(files.prose)
                if !prose.isEmpty {
                    ClampedBody(TranscriptClamp.Body(text: prose),
                                messageID: entry.id,
                                font: TypeScale.font(TypeScale.chatBody),
                                expandedReady: fullBody != nil,
                                onOpen: { openLongBody(prose) },
                                whole: {
                                    MarkdownTextView(text: prose)
                                        .environment(\.markdownBlockIdentifierPrefix,
                                                     "transcriptReply-\(entry.id)")
                                        .accessibilityElement(children: .contain)
                                        .accessibilityLabel("Dunebot said: \(prose)")
                                },
                                expanded: { expandedBody })
                }
                GenUICard(blockID: boardID)
                    .cardColumn()
                    .padding(.vertical, 2)
            } else {
                ClampedBody(TranscriptClamp.Body(text: files.prose),
                            messageID: entry.id,
                            font: TypeScale.font(TypeScale.chatBody),
                            expandedReady: fullBody != nil,
                            onOpen: { openLongBody(files.prose) },
                            whole: {
                                MarkdownTextView(text: files.prose)
                                    .environment(\.markdownBlockIdentifierPrefix,
                                                 "transcriptReply-\(entry.id)")
                                    .accessibilityElement(children: .contain)
                                    .accessibilityLabel("Dunebot said: \(files.prose)")
                            },
                            expanded: { expandedBody })
            }

            // What the reply *sent* — pictures as thumbnails that open the viewer, anything else as
            // a chip — drawn by the same view, with the same box and the same press, as a picture
            // the person attached. A bot's image is not a file.
            if !resolvedAttachments.isEmpty {
                ReferenceAttachmentsView(
                    attachments: resolvedAttachments,
                    profile: bot,
                    // Same key the reader (and the upload path) store under: profile + reference,
                    // never the bare name — two profiles may hold the same file name.
                    cachedBytes: { reference in
                        AttachmentByteCache.data(for: reference.cacheKey(profile: bot))
                    },
                    load: loadReference,
                    onOpenImage: showPicture,
                    onOpenFile: showFile)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            replyFileRows(files.links)

            // The stamp and the glyphs are one line, not two. Stacked, every reply spent a whole
            // extra line on a time and three verbs that belong together — and the user row already
            // reads that way, at this spacing, so the two roles now share one shape.
            HStack(spacing: 8) {
                messageTime
                // Three glyphs on the message itself: speak, copy, answer. Visible at rest — at 45 %
                // they were invisible on a dark surface, which is why they looked absent altogether.
                messageActions
                    .opacity(isHovered || isSpeaking ? 1 : 0.8)
            }
        }
        // The reply is one rounded block against the canvas, the way the reference draws it.
        .replyBubble()
        .frame(maxWidth: .infinity, alignment: .leading)
        .onHover { isHovered = $0 }
        .animation(.easeOut(duration: 0.12), value: isHovered)
        .task(id: cardTaskKey) { await loadCards() }
        return Group {
            if entry.presentation == .commentary {
                DisclosureGroup(isExpanded: $commentaryExpanded) {
                    content
                } label: {
                    Label("Working notes · \(entry.commentaryUpdateCount) updates", systemImage: "text.alignleft")
                        .font(TypeScale.font(TypeScale.sm))
                        .foregroundStyle(Tokens.textTertiary)
                }
            } else {
                content
            }
        }
    }

    // MARK: Native cards

    /// The reply's prose, then one card per marker, in the order the bot wrote them.
    @ViewBuilder
    private func cardBubble(_ scan: CardScan) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            if !scan.prose.isEmpty {
                // The prose around the cards is prose: clamped like any other body, with the card
                // kinds travelling in so a message that is *only* a small structured card is exempt.
                ClampedBody(TranscriptClamp.Body(text: scan.prose, cardKinds: scan.refs.map(\.kind)),
                            messageID: entry.id,
                            font: TypeScale.font(TypeScale.chatBody),
                            expandedReady: fullBody != nil,
                            onOpen: { openLongBody(scan.prose) },
                            whole: {
                                MarkdownTextView(text: scan.prose)
                                    .environment(\.markdownBlockIdentifierPrefix,
                                                 "transcriptReply-\(entry.id)-card")
                                    .accessibilityElement(children: .contain)
                                    .accessibilityLabel("Dunebot said: \(scan.prose)")
                            },
                            expanded: { expandedBody })
            }
            // The offset, not the ref: two identical markers in one reply are still two cards, and
            // `CardRef` would give them one identity.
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
            // The one apology the contract allows, shaped like a card so the bubble does not look
            // like it is still loading.
            CardView(model: .unavailable(CardModel.unavailableMessage), theme: cardTheme)
                .cardColumn()
                .padding(.vertical, 2)
        case .idle, .loading:
            // Nothing yet. Drawing "Card not available" while the read is in the air is a lie that
            // would flash on every scroll; the prose above is already the whole message.
            EmptyView()
        }
    }

    private func loadCards() async {
        guard cardsActive, let fetchCard, let session else { return }
        for ref in cardScan.refs where cardStates[ref.id] == nil {
            cardStates[ref.id] = .loading
            // The row's own message id travels with every read: two replies naming one card file
            // are two snapshots on the host, and one cache entry here would show the wrong one.
            cardStates[ref.id] = await CardLoader.shared.load(ref,
                                                              session: session,
                                                              message: entry.messageID) { id, cardSession, message in
                try await fetchCard(id, cardSession, message)
            }
        }
    }

    /// A tap sends the action's text as the owner's next message, through the composer's own path.
    ///
    /// The tick is optimistic: the card is answered the instant it is tapped, and every other button
    /// locks with it. The send is the same notification a genui board's button posts, so there is no
    /// second delivery path to keep honest.
    private func choose(_ action: Card.Action, ref: CardRef) {
        guard let session else { return }
        cardStates[ref.id] = CardLoader.shared.choose(action,
                                                     cardID: ref.id,
                                                     session: session,
                                                     message: entry.messageID)
        NotificationCenter.default.post(name: .genUICardSend, object: nil,
                                        userInfo: ["text": action.send, "silent": true, "bot": bot])
    }

    // MARK: Actions

    private var reactionPicker: some View {
        VStack(spacing: 5) {
            QuickReactionRow(selected: currentReaction) { emoji in
                toggleReaction(emoji)
                showingReactions = false
            }
            Text("Shared across your devices")
                .font(TypeScale.font(10))
                .foregroundStyle(Tokens.textTertiary)
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 7)
    }

    private var messageActions: some View {
        HStack(spacing: 2) {
            // Six reactions on one press. It sits first because it is the lightest verb on the row
            // and the one a person reaches for while reading.
            if reactionMessage != nil {
                // The popover hangs off this button, not off the row. On the row it anchored to the
                // message's whole width — so it opened below and to the right of the smiley, 465 pt
                // wide, pointing its arrow at nothing in particular.
                actionGlyph("react",
                            systemImage: "face.smiling",
                            tint: currentReaction != nil ? Tokens.accentText : Tokens.textMuted,
                            help: "React to this message") {
                    showingReactions = true
                }
                .popover(isPresented: $showingReactions,
                         attachmentAnchor: .rect(.bounds),
                         arrowEdge: .bottom) {
                    reactionPicker
                }
            }

            actionGlyph("speak",
                        systemImage: isSpeaking ? "stop.fill" : "speaker.wave.2",
                        tint: isSpeaking ? Tokens.accentText : Tokens.textMuted,
                        help: isSpeaking ? "Stop reading this message" : "Read this message aloud") {
                speech.toggle(id: entry.id, text: entry.text)
            }

            actionGlyph("copy", systemImage: "doc.on.doc", help: "Copy this message") {
                copyMessage()
            }

            if let onReply {
                actionGlyph("reply", systemImage: "arrowshape.turn.up.left",
                            help: "Reply to this message") {
                    onReply(entry)
                }
            }

            // No `⋯` here any more (asked for 2026-11-26): every verb on this line is already in the
            // row's menu, and the menu is raised by a right-click anywhere in the row. The keyboard's
            // door to that same menu is the menu bar's *Message Actions…* (⌘⇧M), which acts on the
            // row Tab is on — so nothing here has to be a tab stop, and no control on this line is.
        }
    }

    /// One glyph of the action line.
    ///
    /// None of these is a tab stop (`focusable(false)`): each is a pointer shortcut for a verb that
    /// sits in the row's menu, and the menu — not the glyph — is what the keyboard opens, from the
    /// menu bar's *Message Actions…*. So Tab never walks a row's glyphs and never lands on a small
    /// target that duplicates something already reachable by key.
    private func actionGlyph(_ id: String,
                             systemImage: String,
                             tint: Color = Tokens.textMuted,
                             help: String,
                             action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemImage)
                .font(.system(size: 11, weight: .semibold))
                .foregroundStyle(hoveredAction == id ? Tokens.textPrimary : tint)
                .frame(width: 24, height: 20)
                .background(
                    RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                        .fill(hoveredAction == id ? Tokens.controlHover : .clear)
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .focusable(false)
        .onHover { inside in
            if inside { hoveredAction = id }
            else if hoveredAction == id { hoveredAction = nil }
        }
        .help(help)
        .accessibilityLabel(help)
        .duneFocusQuiet()
    }

    /// The message's own words, not its rendering: what the user copies is what was said.
    private func copyMessage() {
        let pasteboard = NSPasteboard.general
        pasteboard.clearContents()
        pasteboard.setString(entry.displayText, forType: .string)
    }

    // MARK: Read aloud

    private var isSpeaking: Bool { speech.speakingEntryID == entry.id }

    private var readAloudControl: some View {
        Button {
            speech.toggle(id: entry.id, text: entry.text)
        } label: {
            HStack(spacing: 4) {
                Image(systemName: isSpeaking ? "stop.fill" : "speaker.wave.2")
                    .font(.system(size: 9, weight: .semibold))
                Text(isSpeaking ? "Stop" : "Read aloud")
                    .font(TypeScale.font(TypeScale.micro, weight: .medium))
            }
            .foregroundStyle(isSpeaking ? Tokens.accentText : Tokens.textMuted)
            .padding(.horizontal, 6)
            .padding(.vertical, 3)
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusSmall, style: .continuous)
                    .fill(isSpeaking ? Tokens.controlActive : .clear)
            )
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(isSpeaking ? "Stop reading this message" : "Read this message aloud")
        .accessibilityLabel(isSpeaking ? "Stop reading this message" : "Read this message aloud")
        .accessibilityIdentifier("message.readAloud")
        .duneFocusQuiet()
    }

    // MARK: Tool

    private var toolRow: some View {
        // The headline comes from the call's arguments when the host kept them whole: its
        // `context` is a ~80-character preview, often cut mid-object. The status comes from the
        // result — a command that exited 2 is not "done".
        let projection = toolProjection
        return VStack(alignment: .leading, spacing: 6) {
            ToolCard(name: projection.name,
                     summary: ToolPayload.headline(raw: entry.tool?.args)
                        ?? ToolPayload.headline(raw: projection.summary)
                        ?? projection.summary,
                     status: ToolCard.status(ok: !ToolPayload.rememberedFailure(projection.output)),
                     output: projection.output,
                     startsExpanded: false,
                     messageID: entry.id)
                .cardColumn()

            // A tool that saved a picture — a screenshot, a chart — names it in its result. The
            // card keeps the result verbatim, and the picture is drawn under it in the one
            // thumbnail shape: a tool row is a bot's row too, and an image is an image on either.
            if !resolvedAttachments.isEmpty {
                ReferenceAttachmentsView(
                    attachments: resolvedAttachments,
                    profile: bot,
                    cachedBytes: { reference in
                        AttachmentByteCache.data(for: reference.cacheKey(profile: bot))
                    },
                    load: loadReference,
                    onOpenImage: showPicture,
                    onOpenFile: showFile)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    /// A history tool row from the host's projection carries its own `name`, `context` and `args`
    /// (plus `content` for the editing tools), so the card is built from those. The flat-string
    /// split below only covers old rows that predate the projection — those rendered as a card
    /// labelled "tool" with nothing expandable in it.
    private var toolProjection: (name: String, summary: String?, output: String?) {
        if let tool = entry.tool {
            let name = tool.name.isEmpty ? "tool" : tool.name
            return (name, tool.context ?? legacyProjection.summary, tool.detail)
        }
        return legacyProjection
    }

    private var legacyProjection: (name: String, summary: String?, output: String?) {
        let parts = entry.text
            .components(separatedBy: "·")
            .map { $0.trimmingCharacters(in: .whitespacesAndNewlines) }
            .filter { !$0.isEmpty }
        guard let name = parts.first else { return ("tool", nil, nil) }
        let rest = parts.dropFirst()
        return (name, rest.isEmpty ? nil : rest.joined(separator: " · "), nil)
    }

    // MARK: Reasoning

    /// The model's reasoning for a finished turn, kept in the thread.
    ///
    /// Recessed and quiet: it explains the answer rather than competing with it, which is why it
    /// is dim text and not a bubble.
    private var reasoningRow: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button {
                withAnimation(.easeOut(duration: 0.14)) { reasoningOpen.toggle() }
            } label: {
                HStack(spacing: 5) {
                    Text("Thought")
                        .font(TypeScale.font(TypeScale.label))
                        .foregroundStyle(Tokens.textMuted)
                    Image(systemName: reasoningOpen ? "chevron.down" : "chevron.right")
                        .font(.system(size: 8, weight: .medium))
                        .foregroundStyle(Tokens.textTertiary)
                    Spacer(minLength: 0)
                }
                .padding(.vertical, 4)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Thought")
            .accessibilityHint(reasoningOpen ? "Collapse thought" : "Expand thought")
            .duneFocusQuiet()

            if reasoningOpen {
                ClampedBody(TranscriptClamp.Body(text: entry.text),
                            messageID: entry.id,
                            font: TypeScale.font(TypeScale.sm),
                            color: Tokens.textMuted,
                            lineSpacing: 3,
                            whole: {
                                Text(entry.text)
                                    .font(TypeScale.font(TypeScale.sm))
                                    .italic()
                                    .foregroundStyle(Tokens.textMuted)
                                    .lineSpacing(3)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            },
                            expanded: {
                                Text(entry.text)
                                    .font(TypeScale.font(TypeScale.sm))
                                    .italic()
                                    .foregroundStyle(Tokens.textMuted)
                                    .lineSpacing(3)
                                    .textSelection(.enabled)
                                    .fixedSize(horizontal: false, vertical: true)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            })
                    .padding(.bottom, 8)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityLabel("Thought: \(entry.text)")
    }

    // MARK: System

    /// A system line: punctuation, usually — and on 2026-11-25 a whole delegation batch report,
    /// which is why it takes the clamp like any other body. Plain text in both states.
    private var systemRow: some View {
        ClampedBody(TranscriptClamp.Body(text: entry.text),
                    messageID: entry.id,
                    alignment: .center,
                    font: TypeScale.font(TypeScale.label),
                    color: Tokens.textTertiary,
                    lineSpacing: 0,
                    whole: {
                        HStack(spacing: 8) {
                            Hairline(color: Tokens.borderStrong)
                                .frame(width: 18)
                            Text(entry.text)
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.textTertiary)
                                .multilineTextAlignment(.center)
                                .fixedSize(horizontal: false, vertical: true)
                            Hairline(color: Tokens.borderStrong)
                                .frame(width: 18)
                        }
                        .frame(maxWidth: .infinity, alignment: .center)
                    },
                    expanded: {
                        HStack(spacing: 8) {
                            Hairline(color: Tokens.borderStrong)
                                .frame(width: 18)
                            Text(entry.text)
                                .font(TypeScale.font(TypeScale.label))
                                .foregroundStyle(Tokens.textTertiary)
                                .multilineTextAlignment(.center)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true)
                            Hairline(color: Tokens.borderStrong)
                                .frame(width: 18)
                        }
                        .frame(maxWidth: .infinity, alignment: .center)
                    })
    }
}

// MARK: - Previews

private struct TranscriptRowViewPreview: View {
    private let entries: [TranscriptEntry] = [
        TranscriptEntry(id: "1", role: .user, text: "Back up the vault and re-sync docs."),
        TranscriptEntry(id: "2", role: .assistant,
                        text: "Snapshotting the vault first, then I'll diff the `docs/` tree.\n\n1. `rsync` the vault\n2. Diff `docs/`\n\n> Nothing is deleted yet."),
        TranscriptEntry(id: "3", role: .tool,
                        text: "bash · rsync -a ~/vault/ ~/backup/vault/ · 0.8s"),
        TranscriptEntry(id: "4", role: .system, text: "Turn interrupted by you"),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                ForEach(entries) { entry in
                    TranscriptRowView(entry: entry)
                }
            }
            .padding(20)
            .frame(width: Geometry.conversationMeasure, alignment: .leading)
        }
        .background(Tokens.canvas)
        .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Transcript rows") {
    TranscriptRowViewPreview()
}
#endif
