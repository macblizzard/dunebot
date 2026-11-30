import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// How tall the floating foot is right now. The composer grows upward as a draft gets longer, and
/// the transcript needs the number rather than a constant.
private struct ComposerHeightKey: PreferenceKey {
    static var defaultValue: CGFloat = 96
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// The conversation column: header, optional wire banner, the transcript, the blocking
/// requests, the composer.
///
/// One conversation, forever: this pane has no picker and no "new" button. The transcript on
/// screen is whatever `AppModel.selectedSessionID` holds — the bot's stored endless conversation,
/// resumed by `WorkspaceStore` — and it stays put across reconnects.
///
/// Vertical order is the priority order. A banner sits directly under the header so a
/// reconnecting wire is the first thing read; approvals sit directly above the composer
/// because that is where the user's next action is.
struct ConversationPane: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore

    /// The bot this pane last announced as visible, so a teardown cannot clear the dot of the bot
    /// that replaced it (the shell re-creates the pane per bot).
    @State private var shownBotID: String?
    /// Measured from the composer itself, so the transcript's foot and its fade follow a draft that
    /// grew to eight lines rather than a guess at how tall a composer is.
    @State private var composerHeight: CGFloat = 96

    /// The bot's swatch. A window with three bots never leaves you guessing whose conversation you
    /// are typing into: your own bubbles are drawn in the colour of the bot they go to.
    ///
    /// That colour is `BotAvatarTint.resolve`'s answer and nothing else — the drawn avatar's stored
    /// colour when the bot has one, its shape face otherwise. The expression used to be written out
    /// here (and again on the phone), which is why a bot whose avatar was green still bubbled blue.
    private var botTint: Color {
        guard let id = model.selectedBotID else { return Tokens.control }
        return BotAvatarTint.resolve(botID: id,
                                     face: store.botFaces[id],
                                     document: store.botAvatars[id]).color
    }

    var body: some View {
        content
            // The host does not push a bot's replies to the device reading it — the same rule the
            // phone follows, so a Mac left open on a chat stays quiet while the phone still buzzes.
            .task(id: model.selectedBotID) {
                await model.reportPresence(bot: model.selectedBotID)
            }
    }

    private var content: some View {
        VStack(spacing: 0) {
            // Midnight floats the header over the transcript instead of stacking it above: the row
            // costs layout, the content scrolls beneath it, and a hairline would put the bar back.
            // The composer floats the same way, from the other edge.
            ZStack(alignment: .top) {
                Group {
                    if model.selectedSessionID == nil {
                        ConversationEmptyState(model: model, store: store)
                    } else {
                        TranscriptScroll(model: model,
                                         findToggleRequest: store.findToggleRequest,
                                         findRequest: store.findRequest,
                                         findSeed: store.findSeed,
                                         findSeedRequest: store.findSeedRequest,
                                         bottomInset: composerHeight,
                                         userBubbleTint: botTint,
                                         faces: store.botFaces)
                    }
                }
                // Both ends dissolve instead of being cut: the capsule floats over the foot, and
                // the header pill floats over the top — so text passes *under* them and fades out
                // rather than stopping dead at the window edge. The top band is the pill's own
                // height, which is what makes a scrolled transcript read as one surface going
                // edge to edge (the house look; the strip alone was visible before).
                .mask(
                    VStack(spacing: 0) {
                        LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                            .frame(height: Geometry.chatHeaderPill + 18)
                        Color.black
                        LinearGradient(colors: [.black, .clear], startPoint: .top, endPoint: .bottom)
                            .frame(height: max(28, composerHeight))
                    }
                )

                ConversationHeader(model: model, store: store)
            }

            // Everything that belongs to the next thing you do: a broken wire, an approval, the
            // field. It floats, so it is drawn over the transcript rather than after it.
            .overlay(alignment: .bottom) {
                VStack(spacing: 8) {
                    if let banner = bannerKind {
                        ConnectionBanner(banner,
                                         host: model.hostName,
                                         turnRunning: model.isStreaming,
                                         onRetry: { Task { await store.reconnect() } })
                            .padding(.horizontal, Geometry.readingInset)
                    }

                    // The banner's copy is per transport state; a refused token or a malformed
                    // ticket response needs the host's own sentence, and the way to fix it. A host
                    // that has stopped answering is a different fault: pairing again cannot fix an
                    // unreachable host, so that one gets the retry the sidebar and the pane offer.
                    if case .failed(let why) = model.connection, store.isPaired {
                        if model.hostReachable {
                            MacInlineNotice(message: why, actionTitle: "Sign in…") {
                                store.isSignInSheetPresented = true
                            }
                            .padding(.horizontal, Geometry.readingInset)
                        } else {
                            MacInlineNotice(message: why, actionTitle: "Try again") {
                                Task { await store.reconnect() }
                            }
                            .padding(.horizontal, Geometry.readingInset)
                        }
                    }

                    ApprovalInbox(model: model, store: store)
                    MacComposerBar(model: model, store: store)
                }
                .background(
                    GeometryReader { proxy in
                        Color.clear.preference(key: ComposerHeightKey.self, value: proxy.size.height)
                    }
                )
            }

            // The panel's door, while the panel is gone. On the floor, on the panel's own bar
            // line, and drawn *over* the floor as an overlay: it adds no height, moves no
            // transcript and shifts the composer by nothing. It used to be the chat header's
            // leading button, which is the jump this replaces.
            .overlay(alignment: .bottomLeading) {
                if store.isSidebarHidden {
                    SidebarFloorToggle { store.toggleSidebar() }
                        // Fades with the panel's own slide rather than snapping in on its first
                        // frame.
                        .transition(.opacity)
                }
            }
        }
        .onPreferenceChange(ComposerHeightKey.self) { height in
            // A preference arrives on every layout pass; only a real change is worth a state write.
            if abs(height - composerHeight) > 0.5 { composerHeight = height }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Tokens.canvas)
        // Mirrors the phone: the conversation that is on screen is the one whose replies count as
        // read; leaving it (or switching bots) hands the unread dot back to the panel.
        .onAppear {
            shownBotID = model.selectedBotID
            model.setVisibleBot(model.selectedBotID)
        }
        .onChange(of: model.selectedBotID) { _, botID in
            shownBotID = botID
            model.setVisibleBot(botID)
        }
        .onDisappear {
            // Only if this pane's bot is still the visible one: a teardown that lands after the
            // next bot's appearance must not erase the dot state for the bot now on screen.
            if model.visibleBotID == shownBotID {
                model.setVisibleBot(nil)
            }
        }
        // Bot change and appearance both land here, so the chip is never a bot behind.
        .task(id: model.selectedBotID) {
            await store.refreshDuneModelLabel()
        }
        .onChange(of: model.connection) { _ in
            // The chip is a host fact: re-ask when the wire comes back.
            Task { await store.refreshDuneModelLabel() }
        }
        // The one confirmation for both destructive message verbs. `PendingMessageAction` carries the
        // sentence ("this message and the 12 after it will be retired"), so nothing is retired by a
        // single tap and the Mac says exactly what the phone says.
        .alert(model.pendingMessageAction?.title ?? "",
               isPresented: Binding(get: { model.pendingMessageAction != nil },
                                    set: { presented in
                                        if !presented { model.cancelMessageAction() }
                                    }),
               presenting: model.pendingMessageAction) { action in
            Button(action.confirmTitle, role: action.kind == .delete ? .destructive : nil) {
                Task { await model.confirmMessageAction(action) }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { model.cancelMessageAction() }
            .duneFocusQuiet()
        } message: { action in
            Text(action.message)
        }
    }

    private var bannerKind: ConnectionBanner.Kind? {
        guard store.isPaired || store.connectAttempted else { return nil }
        // `.failed` has a real message of its own, which the inline notice below shows
        // verbatim; the banner would only repeat it in vaguer words.
        if case .failed = model.connection { return nil }
        return ConnectionBanner.kind(for: model.connection.transportState)
    }
}

/// Nothing open yet: the three doors (pair, connect, open the bot's conversation) plus the
/// shortcuts worth learning. No "new session": a bot has one conversation and this is where it
/// opens.
private struct ConversationEmptyState: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore
    @Environment(\.openURL) private var openURL

    /// The host this Mac is paired to — never the engine's name. Every sentence below is about
    /// *it*, because a host with no engine at all is a normal host now.
    private var host: String { store.pairing?.displayHost ?? model.hostName }

    /// `true` only when the host itself has stopped answering. `connection` is `.connected` for any
    /// host that answers `/v1/health`, so an un-live state here is unreachable-or-dialling, never
    /// "the relay isn't up".
    private var unreachable: Bool {
        guard store.isPaired, !model.connection.isLive, !disconnected else { return false }
        return true
    }

    /// The person pressed Disconnect. Still paired, deliberately not connected — which is not the
    /// host failing and must not be reported as one.
    private var disconnected: Bool {
        guard store.isPaired else { return false }
        if case .offline = model.connection { return true }
        return false
    }

    private var title: String {
        if model.isOpeningConversation {
            return store.botTitle.map { "Opening \($0)…" } ?? "Opening…"
        }
        if !store.isPaired { return "No host paired" }
        if disconnected { return "Disconnected from \(host)" }
        if unreachable {
            return model.connection == .connecting ? "Reaching \(host)…" : "\(host) isn't answering"
        }
        if model.bots.isEmpty { return "No bots yet" }
        if model.selectedBotID == nil { return "Pick a bot" }
        guard let name = store.botTitle else { return "No bot selected" }
        return "Start the conversation with \(name)"
    }

    private var subtitle: String {
        // The pane is empty for one round trip, not because there is nothing to show: saying
        // "start the conversation" here told the user their history was gone.
        if model.isOpeningConversation {
            return "Resuming the conversation you already have — it comes back where you left it."
        }
        if !store.isPaired {
            return "Paste your host's wss:// URL and device token. Nothing leaves this Mac until you do."
        }
        if disconnected {
            return "This Mac is still paired with \(host). Connect to read its bots again."
        }
        if unreachable {
            // A real outage still says so, and still offers the retry below — silence over a dead
            // host would be worse than the banner.
            return model.connection == .connecting
                ? "Asking \(host) whether it is up."
                : "Check that \(host) is reachable on the tailnet, then try again."
        }
        if model.bots.isEmpty {
            // The host answered and has nothing to open: a state to act on, in the host's own web
            // app, not a failure to retry forever.
            return "This host has no bots yet. Create one in \(host)'s web app, then check again."
        }
        if model.selectedBotID == nil {
            return "Choose a bot in the panel on the left; its conversation opens beside it."
        }
        return "Each bot has a single conversation that picks up where it left off. Opening it resumes that history — nothing is thrown away."
    }

    private var icon: String {
        if model.isOpeningConversation { return "ellipsis.bubble" }
        if !store.isPaired { return "link.badge.plus" }
        if disconnected { return "bolt.horizontal.circle" }
        if unreachable { return "antenna.radiowaves.left.and.right.slash" }
        if model.bots.isEmpty { return "person.2.slash" }
        return "bubble.left.and.bubble.right"
    }

    var body: some View {
        VStack(spacing: 12) {
            Spacer(minLength: 0)

            // A fresh install is the one state that shows the product rather than a symbol: this Mac
            // has no host, so what is on screen is Dunebot itself and the single door to a host. The
            // lockup is the brand's own artwork (`DunebotLockup`, copied into the shared catalog both
            // apps compile) — mark, wordmark and tagline in one image, the same file the splash and
            // the lockups elsewhere use. Every other state keeps its symbol. No plate and no rounded
            // corners: the lockup's field is the boot surface's own `night` (`Tokens.bootSurface`,
            // which the background below paints in this state), so artwork and page are one
            // continuous surface and the mark floats on it.
            if !store.isPaired {
                Image("DunebotLockup")
                    .resizable()
                    .interpolation(.high)
                    .aspectRatio(contentMode: .fit)
                    .frame(width: 260)
                    .accessibilityHidden(true)
                    .padding(.bottom, 4)
            } else {
                Image(systemName: icon)
                    .font(.system(size: 22, weight: .light))
                    .foregroundStyle(Tokens.textDim)
            }

            Text(title)
                .font(TypeScale.font(Tokens.textLG, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)

            Text(subtitle)
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .multilineTextAlignment(.center)
                .frame(maxWidth: 340)
                .fixedSize(horizontal: false, vertical: true)

            if !store.isPaired {
                DuneButton("Sign in…", systemImage: "person.crop.circle", kind: .primary, size: .small) {
                    store.isSignInSheetPresented = true
                }
            } else if disconnected {
                DuneButton("Connect", systemImage: "bolt.horizontal", kind: .primary, size: .small) {
                    Task { await store.connect() }
                }
            } else if unreachable {
                // A host that really is down still gets the one action that can fix it. It is the
                // host being asked again — not the engine's relay — so a host with no engine is
                // never told to connect to something it does not have.
                DuneButton("Try again",
                           systemImage: "arrow.clockwise",
                           kind: .primary,
                           size: .small,
                           isBusy: model.connection == .connecting) {
                    Task { await store.reconnect() }
                }
            } else if model.bots.isEmpty {
                if let webApp = store.pairing?.webAppURL {
                    DuneButton("Create a bot in the web app",
                               systemImage: "safari",
                               kind: .primary,
                               size: .small) { openURL(webApp) }
                }
                DuneButton("Check again", systemImage: "arrow.clockwise", kind: .secondary, size: .small) {
                    Task { await store.loadBots() }
                }
            } else if model.selectedBotID != nil && !model.isOpeningConversation {
                DuneButton("Open conversation",
                              systemImage: "bubble.left",
                              kind: .secondary,
                              size: .small) {
                    store.startConversation()
                }
            }

            Text("⌘K commands · ⌘↩ send · ⌘. interrupt")
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textDim)
                .padding(.top, 4)

            Spacer(minLength: 0)
        }
        .padding(24)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        // The first-run state is the app's own splash — the lockup is on screen — so it paints the
        // boot surface (`Tokens.bootSurface`, the brand's night the artwork's field is baked in)
        // rather than a theme canvas: a canvas here is exactly the mismatched box on the splash. A
        // paired state has no artwork on it and stays on the theme's canvas.
        .background(store.isPaired ? Tokens.canvas : Tokens.bootSurface)
    }
}

// MARK: - Previews

private struct ConversationPanePreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        ConversationPane(model: store.model, store: store)
            .frame(width: Geometry.conversationMeasure + 240, height: 720)
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

private struct ConversationPaneEmptyPreview: View {
    @StateObject private var store = PreviewWorkspace.store(.empty)

    var body: some View {
        ConversationPane(model: store.model, store: store)
            .frame(width: Geometry.conversationMeasure + 240, height: 600)
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Conversation") {
    ConversationPanePreview()
}
#endif

#if DEBUG
#Preview("Conversation · nothing open") {
    ConversationPaneEmptyPreview()
}
#endif
