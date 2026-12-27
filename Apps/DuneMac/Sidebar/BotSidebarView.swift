import AppKit
import DuneAppKit
import DuneKit
import DuneUI
import SwiftUI

/// How wide the top row's two verbs are.
///
/// The title-bar band behind that row is laid out to stop here. `TitlebarDragArea` is an AppKit
/// view, and its `mouseDown` takes the press and runs the window's own drag loop — an event that
/// lands on it is gone before SwiftUI hears about it. So the band ends where the verbs begin
/// instead of being drawn under them and hoping the controls win the hit test.
private struct VerbsWidthKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = max(value, nextValue())
    }
}

/// The left panel: **bots, and the conversations behind them**.
///
/// This is the phone's bot list on the desktop. One row per Dunebot profile — name, description,
/// pin, hide, unread dot, context menu — and clicking a row opens that bot's single endless
/// conversation in the pane on the right. There is no session browser under it and no "new session"
/// button: a bot has one conversation, and the app resumes it.
///
/// The search is one field with two halves: from two characters on, the phrase goes to the host,
/// which scans **every bot's conversation** and answers with snippets, drawn above the rows; below
/// that, and alongside it, the same phrase filters bot names. Both halves are one combined list to
/// the keyboard — findings first, then bots — so Up/Down and Return work without the user having to
/// know which half a row came from.
///
/// The panel has two rows of chrome, and the list scrolls between them: an **attention** row at the
/// top (the bell for everything waiting, then the ＋ that adds and manages), and a **floor** row at
/// the bottom (Settings on the left; search and the panel's own toggle on the right). The split is
/// on purpose: the top row is what the panel *is for* — the bots and what they have waiting — and
/// the bottom row is what the panel *sits in* — the app's settings, the way back to a narrower
/// list, and the finder. Neither row scrolls away with the list.
///
/// Connection, reconnect, latency and devices live in Settings ▸ Connection, which stays
/// reachable with no bot selected and no host paired.
struct BotSidebarView: View {
    @ObservedObject var model: AppModel
    @ObservedObject var store: WorkspaceStore

    /// Hidden bots are a view preference; this reveals them so nothing becomes unreachable.
    @State private var showsHiddenBots = false

    /// The live bot filter. Matched case-insensitively against name and id by `SidebarBotList`, and
    /// — when it is two characters or longer — sent to the host, which searches every bot's
    /// conversation and answers with findings. One field, two halves of one answer: the findings are
    /// drawn above the rows by the same list.
    @State private var searchQuery = ""
    /// Search is a button, not a box: the field only exists while it is being used, so the row
    /// holds four glyphs and the list gets the width back.
    @State private var isSearching = false
    /// The bell's popover: everything waiting, drawn from the same unread state the rows are.
    @State private var showsNotifications = false
    /// The provider-usage popover. One press opens it, and opening it is the only thing that asks
    /// the host for numbers — there is no timer behind this button.
    @State private var showsUsage = false
    /// Where the keyboard is in the combined answer (findings first, then bots). Owned here because
    /// the keys arrive here; drawn by `SidebarBotList` because the rows live there.
    @State private var searchSelection = SidebarSearchSelection()
    /// The debounce in flight. Cancelled by the next keystroke, so a fast typist asks the host once.
    @State private var searchTask: Task<Void, Never>?

    /// The ＋'s hover. Written by the `PointerButton` overlay's own tracking area, which is the
    /// only thing that hears both crossings over a menu control near a scroll view.
    @State private var isAddMenuHovered = false
    /// The ＋'s menu target, retained while the menu tracks: `NSMenuItem.target` is weak.
    @State private var addMenuRouter: AddMenuRouter?
    /// How wide the row's two verbs are, measured by the header. The title-bar band behind the row
    /// is laid out to stop at this width — see `header` and `VerbsWidthKey`.
    @State private var verbsWidth: CGFloat = 0


    @State private var pendingRoomDelete: RoomSummary?

    var body: some View {
        VStack(spacing: 0) {
            header
            // The list takes every point between the two rows of chrome: on this screen the bots
            // *are* the panel, and the two bars are its frame rather than blocks above and below it.
            ZStack(alignment: .bottom) {
                content
                    .padding(.horizontal, Geometry.sidebarInset)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                    // Rows dissolve at both ends instead of being cut off by the header and the
                    // floor: 26 pt of gradient each way, fixed rather than a fraction, so a short
                    // list does not fade away to nothing and a long one does not lose a row to the
                    // blur. The top half is a mask (there is nothing behind the rows but the panel
                    // itself); the bottom half is the floor's own scrim, drawn as a sibling so it
                    // can blend the bar's fill upward into the list.
                    .mask(listFade)
                bottomDissolve
                    .frame(height: Self.dissolveHeight)
                    .allowsHitTesting(false)
            }
            bottomChrome
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Tokens.sidebar)
        .task {
            await model.refreshDisabledBots()
            await model.refreshRooms()
            // Groups live on the host and the other device writes them too, so the list asks for
            // them whenever the panel appears rather than trusting what the last launch left.
            await model.loadBotCategories()
        }
        .confirmationDialog(
            pendingRoomDelete.map { "Delete \($0.name)?" } ?? "Delete this group chat?",
            isPresented: Binding(get: { pendingRoomDelete != nil },
                                 set: { if !$0 { pendingRoomDelete = nil } }),
            titleVisibility: .visible
        ) {
            Button("Delete group chat", role: .destructive) {
                guard let room = pendingRoomDelete else { return }
                pendingRoomDelete = nil
                Task {
                    try? await model.disbandRoom(room.id)
                    await model.refreshRooms()
                }
            }
            .duneFocusQuiet()
            Button("Cancel", role: .cancel) { pendingRoomDelete = nil }
            .duneFocusQuiet()
        } message: {
            Text("The room is removed from every device. Its transcript stays on the host.")
        }
        .sheet(isPresented: $store.isAddBotPresented) {
            AddBotSheet(
                // The host's three harnesses, read here so the sheet's picker is the host's answer
                // and not a list this app keeps a copy of. A host that cannot answer leaves the
                // picker empty; Create still works and the host picks its first installed driver.
                loadHarnesses: { HarnessOption.options(from: (try? await model.providerCredentials()) ?? []) }
            ) { name, description, face, harness in
                // No soul: who the bot is lives in its settings, where it can be edited later.
                let created = try await model.addBot(name: name, description: description, soul: "",
                                                     harness: harness)
                if let face { try? await store.saveBotFace(botID: created, face: face) }
            }
            .duneSheetChrome()
        }
        .sheet(isPresented: $store.isStartGroupChatPresented) {
            StartGroupChatSheet(
                bots: model.bots,
                icons: store.botFaces,
                onCreate: { name, members in
                    try await model.startGroupChat(name: name.isEmpty ? "Group chat" : name,
                                                   members: members)
                },
                onCreated: { room in model.openRoom(room) })
            .duneSheetChrome()
        }
        .sheet(isPresented: $store.isGroupChatsPresented) {
            GroupChatsSheet(
                load: { try await model.groupChats() },
                onOpen: { room in model.openRoom(room) },
                onNew: { store.isStartGroupChatPresented = true })
            .duneSheetChrome()
        }
        .sheet(isPresented: $store.isManageBotsPresented) {
            ManageBotsSheet(
                bots: model.bots,
                hidden: { model.isHidden(botID: $0) },
                disabled: model.disabledBots,
                onToggleHidden: { model.toggleHidden(botID: $0) },
                onToggleEnabled: { profile, enabled in
                    try await model.setBotEnabled(profile, enabled)
                },
                onDelete: { profile in try await model.deleteBot(profile) },
                categories: model.botCategories,
                categoryID: { model.categoryID(for: $0) },
                onSetCategory: { profile, category in
                    try await model.setBotCategory(profile, to: category)
                })
            .duneSheetChrome()
        }
    }

    // MARK: Header

    /// The panel's chrome rows.
    ///
    /// 34 pt tall each — the same height as the chat header's pill — and the list scrolls between
    /// them. The top one holds two verbs and nothing else: the bell for what is waiting and the ＋
    /// that adds and manages. Search, the panel's own toggle and Settings are views *of the window*
    /// rather than of the list, so they live on the floor row, where a hand already is when it has
    /// reached the end of the roster.
    private var header: some View {
        // The row of verbs does not change when search opens: the field drops in **above the floor
        // bar**, under the list. Opened in place, the field took this row's own line — the traffic
        // lights' line — and blended into the window's chrome (reported 2026-11-14).
        HStack(spacing: 2) {
            // Every control in one cluster on the right, none on the left: the row is a row of
            // verbs for the list below it, and a verb split across both edges reads as two
            // groups when it is one.
            // The empty left half of this row is a title bar, not dead space: drag it to move the
            // window and double-click it to zoom/restore. The system 6 pt strip above the row works,
            // but that is a very small target — "I can't double click anywhere on the sidebar top"
            // (reported 2026-11-17).
            TitlebarDragArea()
                .frame(maxWidth: .infinity)

            // The verbs as one measured box. The band drawn below stops at this box's leading
            // edge; it used to run under it, and an AppKit drag view under a control is a view
            // that eats the control's press (see the band's own comment).
            HStack(spacing: 2) {
                notificationsButton
                usageButton
                addMenu
            }
            .background(
                GeometryReader { proxy in
                    Color.clear.preference(key: VerbsWidthKey.self, value: proxy.size.width)
                }
            )
        }
        .padding(.horizontal, Self.barInset)
        // The traffic-light strip: the panel's fill runs to the window's top edge and the row
        // sits on the lights' own line. 34 pt tall so its centre — 4 plus half — is 21, the
        // same line as the chat header's pill.
        .padding(.top, WorkspaceShell.titlebarStrip + Self.barInset)
        .frame(height: WorkspaceShell.titlebarStrip + 30 + Self.barInset * 2)
        // Gaps between the buttons belong to the title bar too — one band across the sidebar top,
        // so a double-click on the empty row zooms the window — but **never the buttons' own
        // boxes**. `TitlebarDragArea` is an AppKit view whose `mouseDown` takes the press and runs
        // the window's drag loop, so a band under a control is a band that eats that control's
        // click: the ＋ opened on some presses and not others, depending on which of the two won
        // the hit test at that pixel, and a click on the box's edge was lost outright.
        // So the band is [the row's empty width][the verbs' width], and the second half is
        // nothing at all — not a view that declines the press, but no view.
        .background(alignment: .top) {
            HStack(spacing: 0) {
                TitlebarDragArea()
                    .frame(maxWidth: .infinity)
                // The verbs, plus the row's own trailing inset: the hole has to begin at the
                // verbs' **leading** edge, which is `barInset` in from the band's right edge. Sized
                // to the glyphs alone it would still cover the bell's outer 10 pt.
                Color.clear
                    .frame(width: verbsWidth + Self.barInset)
            }
            .frame(height: WorkspaceShell.titlebarStrip + 30 + Self.barInset * 2)
        }
        .onPreferenceChange(VerbsWidthKey.self) { width in
            // One extra layout pass after the first, and a state write only on a real change.
            if abs(width - verbsWidth) > 0.5 { verbsWidth = width }
        }
        .padding(.bottom, Self.barInset)
    }

    /// Everything waiting, one tap away.
    ///
    /// The glyph wears a dot, not a number: "something is waiting" is what the row is for, and the
    /// list behind the bell says which bot and how many. The count is already on the rows and in the
    /// bots' own badges; a number here would be the third place to disagree.
    private var notificationsButton: some View {
        DuneIconButton("bell", label: "Waiting for you", size: .bar) {
            showsNotifications.toggle()
        }
        // ⇧⌘N: the ⌘N a Mac user reaches for was freed when "New Session" went away (a bot has one
        // conversation), and nothing in the window takes it. It exists only while this panel does —
        // the bell is the panel's own door. Read from the registry (Settings → Shortcuts, row
        // "Waiting for You"), like every other key in the app: this is a view rather than a menu
        // item, so SwiftUI re-applies the equivalent as soon as the binding changes.
        .duneShortcut("bell.waiting", using: store.shortcuts)
        // A dot for anything behind this bell: replies, or a host update. The update row is the
        // reason a dot can be up with no bot waiting.
        .waitingDot(!waitingBots.isEmpty || store.model.hostUpdate?.wantsAttention == true)
        // The tooltip is the registry's answer too: a help tag that outlived a rebind would teach
        // the old key, which is the drift this feature exists to end.
        .help("Waiting for you (\(store.shortcuts.label("bell.waiting") ?? "no shortcut"))")
        .popover(isPresented: $showsNotifications, arrowEdge: .top) {
            WaitingBotsInbox(bots: waitingBots,
                             hostUpdate: store.model.hostUpdate,
                             onOpen: { botID in
                                 self.showsNotifications = false
                                 // Opening the row *is* reading it: the badge goes through the same door the pet and
                                 // the row's dot use, so the count, the dot and the read mark move together.
                                 self.store.selectBot(botID)
                                 self.store.model.markBotRead(botID)
                             },
                             onUpdateHost: {
                                 // Never on a timer: the press is the whole permission this has.
                                 Task { await self.store.model.beginHostUpdate() }
                             },
                             onDismissHostUpdate: { self.store.model.dismissHostUpdate() })
            .frame(width: 300)
            // A popover hands keyboard focus to its first control, and macOS drew the blue ring
            // around that row as if it were selected. The rows keep their focus (Space/Return still
            // opens one) — only the ring is gone, and the hover fill is the feedback.
            .duneFocusQuiet()
        }
        .accessibilityIdentifier("sidebar.notifications")
    }

    /// What each provider has left, between "what is waiting" and "what can I start".
    ///
    /// The glyph is a gauge because the answer is a fraction: a bell says something happened, the
    /// ＋ says do something, and this says how much of the month is already spent. The numbers are
    /// the host's (`GET /v1/providers/usage`), so the popover never invents one.
    private var usageButton: some View {
        DuneIconButton("gauge.with.dots.needle.50percent", label: "Provider usage", size: .bar) {
            showsUsage.toggle()
        }
        .help("Provider usage")
        .popover(isPresented: $showsUsage, arrowEdge: .top) {
            ProviderUsagePane(model: model)
                .duneFocusQuiet()
        }
        .accessibilityIdentifier("sidebar.usage")
    }

    // MARK: Floor

    /// The panel's floor: the search field while it is open, then the bar. Both are chrome, and both
    /// stay put while the list scrolls between them. Escape and the keyboard's walk over the search
    /// rows live here, next to the field they belong to.
    ///
    /// The field **expands above the bar** rather than taking part of it: the bar's grouping —
    /// Settings left, search and the toggle right — is the panel's geometry, and a row that
    /// re-flowed when someone typed would move the toggle out from under the pointer mid-gesture.
    private var bottomChrome: some View {
        VStack(spacing: 0) {
            if isSearching {
                searchRow
            }
            bottomBar
        }
        .onExitCommand { if isSearching { closeSearch() } }
        .animation(.easeOut(duration: 0.12), value: isSearching)
        // The keyboard walks the same list the pointer sees. Recomputed whenever a finding or a bot
        // arrives; `SidebarSearchSelection` keeps the cursor on its row, or drops it if that row is
        // gone.
        .onChange(of: searchRows) { _, rows in searchSelection.update(rows: rows) }
    }

    /// The live field, opened by the magnifier on the bar below it.
    private var searchRow: some View {
        HStack(spacing: 6) {
            MacSidebarSearchField(text: $searchQuery,
                                  prompt: "Search bots and messages",
                                  onMoveUp: { moveHighlight(-1) },
                                  onMoveDown: { moveHighlight(1) },
                                  onSubmit: { openHighlighted() },
                                  onEscape: { closeSearch() },
                                  autofocuses: true)
                .onChange(of: searchQuery) { _, typed in searchTranscripts(for: typed) }
                .layoutPriority(1)
                .accessibilityIdentifier("sidebar.botSearch")

            DuneIconButton("xmark", label: "Close search", size: .small) { closeSearch() }
                .help("Close search (esc)")
        }
        .padding(.horizontal, Geometry.sidebarInset)
        .padding(.bottom, 6)
        .accessibilityIdentifier("sidebar.searchRow")
    }

    /// Settings on the left; a waiting update, search and the panel's own toggle on the right.
    ///
    /// Two groups on two edges because they are two kinds of verb: a destination that leaves the
    /// panel, and the controls of the panel itself. The bar is the panel's own fill and carries no
    /// hairline — `bottomDissolve` above it is the separator, the same 26 pt the header draws at the
    /// other end, so the list dissolves into the bar rather than being cut by its top edge.
    private var bottomBar: some View {
        HStack(spacing: 2) {
            SettingsLink {
                Image(systemName: "gearshape")
                    .font(TypeScale.font(BarIconScale.of(TypeScale.label)))
                    .foregroundStyle(Tokens.textMuted)
                    .frame(width: BarIconScale.of(24), height: BarIconScale.of(24))
                    .hoverFill(rest: .clear, hover: Tokens.controlHover, radius: Tokens.radiusControl)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help("Settings")
            .accessibilityLabel("Settings")

            DuneIconButton("square.grid.2x2", label: "More hub", size: .bar) {
                NotificationCenter.default.post(name: .duneShowMoreHub, object: nil)
            }
            .help("More")

            Spacer(minLength: 0)

            // A waiting update, where the panel's own verbs are — immediately left of search.
            //
            // This glyph is the whole reminder now: the launch check reports what it found here
            // instead of opening Sparkle's alert over the window (`UpdateReminder`). It exists only
            // while a version is waiting, and its press runs the same *user-initiated* check the
            // menu bar and Settings → About run, so Sparkle's own download-and-install UI does the
            // work. `isInstallingUpdate` latches for the round trip, which is what turns the press
            // into a spinner rather than a second check.
            if let version = store.updateAvailable {
                DuneIconButton("arrow.down.circle",
                                 label: store.isInstallingUpdate
                                     ? "Downloading \(version)"
                                     : "Update to \(version) available",
                                 size: .bar,
                                 isBusy: store.isInstallingUpdate) {
                    store.installAvailableUpdate()
                }
                .accessibilityIdentifier("sidebar.updateAvailable")
            }

            DuneIconButton("magnifyingglass",
                             label: isSearching ? "Close search" : "Search bots and messages",
                             size: .bar) {
                if isSearching { closeSearch() } else { isSearching = true }
            }
            .help(isSearching ? "Close search (esc)" : "Search bots and messages")

            // The panel's own toggle, where Midnight keeps it. The chat header shows one only
            // while this panel is hidden, so the door is never gone.
            DuneIconButton("sidebar.left", label: "Hide the bot panel", size: .bar) {
                store.toggleSidebar()
            }
            .help("Hide the bot panel")
        }
        // The same inset on both edges as the top row, so Settings in the left corner and the
        // toggle in the right corner sit the same distance in as the bell and ＋ above them.
        .padding(.horizontal, Self.barInset)
        .frame(height: Self.bottomBarHeight)
        .background(Tokens.sidebar)
        .accessibilityIdentifier("sidebar.bottomBar")
    }

    // MARK: Waiting

    /// The bell's list, built from the model's own unread state and nothing else.
    ///
    /// `unreadCounts` / `unreadBots` are the authority (the pets and the row dots read them too), the
    /// roster supplies the names, the preview cache supplies the line under each name, and the face
    /// store supplies the avatar. No second counter lives anywhere in this view.
    private var waitingBots: [WaitingBot] {
        WaitingBots.rows(unread: store.model.unreadBots,
                         counts: store.model.unreadCounts,
                         names: waitingNames,
                         previews: store.model.botPreviews,
                         faces: waitingFaces,
                         times: store.model.botPreviewTimes)
    }

    private var waitingNames: [String: String] {
        Dictionary(store.model.bots.map { ($0.id, $0.displayName) }, uniquingKeysWith: { first, _ in first })
    }

    private var waitingFaces: [String: String] {
        store.botFaces.mapValues { $0.raw }
    }

    /// The combined answer, in the order the keyboard walks it: findings first, then the bots whose
    /// names match. The list draws its own copy of this order from the same helpers; this one exists
    /// so Up/Down and Return know what "the next row" is without asking a view.
    private var searchRows: [SidebarSearchRow] {
        guard isSearching else { return [] }
        return SidebarSearch.rows(hits: activeHits, botIDs: matchingBotIDs)
    }

    /// The bots the query matches, in the order the list draws them: visible first, then the hidden
    /// ones when the panel is showing them. The rule is `AppSearch`'s — name, id and last message —
    /// so the keyboard's walk and the rows the list draws are the same set.
    private var matchingBotIDs: [String] {
        guard isSearching else { return [] }
        var ids = model.orderedBots
            .filter { SidebarSearch.matches($0, query: searchQuery,
                                            lastMessage: model.botPreviews[$0.id]) }
            .map(\.id)
        if showsHiddenBots {
            ids += model.bots
                .filter {
                    model.isHidden(botID: $0.id)
                        && SidebarSearch.matches($0, query: searchQuery,
                                                 lastMessage: model.botPreviews[$0.id])
                }
                .map(\.id)
        }
        return ids
    }

    /// Findings only while they answer the phrase in the field: a late answer to an older query is
    /// not something Return should open.
    private var activeHits: [BotSearchHit] {
        guard isSearching else { return [] }
        let phase = SidebarSearch.phase(query: searchQuery,
                                        answered: model.searchQuery,
                                        running: model.searchRunning,
                                        hits: model.searchPage.hits.count,
                                        botMatches: matchingBotIDs.count)
        return phase == .results ? model.searchPage.hits : []
    }

    // MARK: - Search

    /// Typing is not a search per keystroke.
    ///
    /// Two layers, on purpose. Here: a 200 ms quiet period, with the previous wait cancelled, so a
    /// fast typist produces one request rather than one per character. In `AppModel`: a token that
    /// every answer is checked against, so an answer to an older phrase that is already on the wire
    /// cannot land on top of a newer one. The debounce keeps the wire quiet; the token keeps it
    /// correct.
    private func searchTranscripts(for typed: String) {
        searchTask?.cancel()
        let needle = SidebarSearch.trimmed(typed)
        guard needle.count >= SidebarSearch.minimumQuery else {
            // Below the host's floor nothing is asked, and the previous answer is dropped at once:
            // leaving it under a one-character field would describe a search nobody is running.
            searchTask = Task {
                // …unless a later keystroke overtook this one before it ran.
                guard SidebarSearch.trimmed(searchQuery).count < SidebarSearch.minimumQuery else { return }
                await store.model.searchTranscripts("")
            }
            return
        }
        searchTask = Task {
            try? await Task.sleep(nanoseconds: 200_000_000)
            guard !Task.isCancelled else { return }
            // A request that wakes up after the field moved on is not sent at all.
            guard SidebarSearch.trimmed(searchQuery) == needle else { return }
            await store.model.searchTranscripts(needle)
        }
    }

    private func moveHighlight(_ direction: Int) {
        // The rows may have arrived since the last keystroke; adopt them before moving.
        searchSelection.update(rows: searchRows)
        searchSelection.move(by: direction)
    }

    /// Return: open the row the keyboard is on, or the first row when it has not chosen one yet.
    private func openHighlighted() {
        searchSelection.update(rows: searchRows)
        guard let row = searchSelection.opening else { return }
        open(row)
    }

    private func open(_ row: SidebarSearchRow) {
        switch row {
        case .bot(let id):
            store.selectBot(id)
        case .message(let id):
            guard let hit = model.searchPage.hits.first(where: { $0.id == id }) else { return }
            openHit(hit)
        }
    }

    /// A finding, opened.
    ///
    /// The bot's conversation is resumed first — that is what `selectBot` means on this app — and
    /// then the reader is put at the message: see `WorkspaceStore.openSearchHit`. The phrase goes
    /// with it, because that is what the conversation's own find bar needs to land on the row.
    private func openHit(_ hit: BotSearchHit) {
        store.openSearchHit(hit, query: searchQuery)
    }

    private func closeSearch() {
        searchTask?.cancel()
        searchTask = nil
        withAnimation(.easeOut(duration: 0.12)) {
            isSearching = false
            searchQuery = ""
        }
        searchSelection.clear()
        Task { await store.model.searchTranscripts("") }
    }

    /// The plus. Drawn in SwiftUI, answered by AppKit — see `PointerButton`.
    ///
    /// It used to be a borderless `Menu` with a `HoverReporter` behind it. That gave the hover but
    /// not the press: an `NSPopUpButton`'s cell resolves a click through the label's content shape,
    /// so the centre of the square was dead while its edges worked, and a `Menu`'s own highlight
    /// fought the fill. One `NSView` that *is* the target fixes both — every pixel is the press
    /// target, and the tracking area it installs hears both crossings.
    ///
    /// At rest the square carries no chrome at all: on this dark panel a resting fill reads as a
    /// permanently hovered button. Hover adds the fill, the hairline and the full-ink glyph together.
    private var addMenu: some View {
        Image(systemName: "plus")
            .font(.system(size: BarIconScale.of(11), weight: .semibold))
            .foregroundStyle(isAddMenuHovered ? Tokens.textPrimary : Tokens.textSecondary)
            .frame(width: BarIconScale.of(24), height: BarIconScale.of(24))
            .background(
                RoundedRectangle(cornerRadius: BarIconScale.of(7), style: .continuous)
                    .fill(isAddMenuHovered ? Tokens.controlHover : Color.clear)
            )
            .overlay(
                RoundedRectangle(cornerRadius: BarIconScale.of(7), style: .continuous)
                    .strokeBorder(isAddMenuHovered ? Tokens.borderStrong : Color.clear, lineWidth: 1)
            )
            .overlay(
                PointerButton(label: "Bot list menu",
                              tooltip: "Add a bot, start a group chat, manage the list",
                              onHover: { isAddMenuHovered = $0 },
                              onPress: { presentAddMenu() })
            )
            // A window that opens with the pointer already here must not start bright: hover is
            // something the pointer does, not something the view remembers.
            .onAppear { isAddMenuHovered = false }
    }

    /// The ＋ a real menu button is: pressed on the way down, and the menu's own tracking loop
    /// owns the mouse-up. `popUp` takes screen coordinates when `in:` is nil, and the pointer is
    /// exactly where the press just was.
    private func presentAddMenu() {
        let router = AddMenuRouter()
        router.addBot = { store.isAddBotPresented = true }
        router.startGroupChat = { store.isStartGroupChatPresented = true }
        router.manageBots = { store.isManageBotsPresented = true }
        router.newCategory = { BotMenuRouter.shared.requestNewCategory() }
        router.toggleHidden = { showsHiddenBots.toggle() }
        router.markAllRead = { store.model.markAllRead() }
        let menu = router.menu(showsHidden: showsHiddenBots, hasUnread: store.model.hasAnyUnread)
        menu.appearance = NSApp.effectiveAppearance
        // Retained for the life of the menu: `NSMenuItem.target` is not a strong reference.
        addMenuRouter = router
        _ = menu.popUp(positioning: nil, at: NSEvent.mouseLocation, in: nil)
        addMenuRouter = nil
    }

    /// The top of the list's dissolve: transparent at the header's edge, solid 26 pt down.
    ///
    /// Drawn as a mask so it costs no colour of its own and follows the theme. The other end of the
    /// list is `bottomDissolve` — the same 26 pt, mirrored, drawn in the panel's own fill above the
    /// floor bar.
    private var listFade: some View {
        VStack(spacing: 0) {
            LinearGradient(colors: [.clear, .black], startPoint: .top, endPoint: .bottom)
                .frame(height: Self.dissolveHeight)
            Color.black
        }
    }

    /// The bottom of the same dissolve, mirrored: the bar's fill rising into the list.
    ///
    /// Exactly the top fade's height, and its colours in the panel's own terms — `Tokens.sidebar` at
    /// the bar, fading to nothing upward — so rows approaching the floor dissolve into the bar
    /// instead of stopping dead at its edge. This is why the bar carries no hairline of its own: the
    /// gradient *is* the separation, and the two rows of chrome are framed the same way.
    private var bottomDissolve: some View {
        LinearGradient(colors: [Tokens.sidebar, Tokens.sidebar.opacity(0)],
                       startPoint: .bottom,
                       endPoint: .top)
            .frame(maxWidth: .infinity)
    }

    /// The height of one end of the dissolve — 26 pt, the same at the top and the bottom.
    private static let dissolveHeight: CGFloat = 26

    /// An icon's margin to the panel's edge in the chrome rows — the same on all four sides, so a
    /// control in the corner is inset as far from the left as from the top (owner: "a bit more
    /// padding with top and bottom, and sort of equal distance from the border on the corner").
    static let barInset: CGFloat = 10

    /// The floor bar's height: the top row's, so the two rows of chrome read as one frame.
    /// A 30 pt icon plus `barInset` above and below it.
    private static let bottomBarHeight: CGFloat = 30 + barInset * 2

    // MARK: Content

    @ViewBuilder
    private var content: some View {
        if !store.isPaired {
            unpairedState
        } else if model.bots.isEmpty {
            // No "finding bots" state of its own: while the roster is being asked for, the launch
            // screen is what covers this panel (`BootScreen` / `LaunchGateView`), and a spinner
            // behind a splash is a second, invisible loading state. The states below are the ones
            // that can still be true once the gate has opened — a host that failed, a host that is
            // not connected (the deadline's path, with its own Connect button), or a host that
            // answered with no bots at all.
            if let error = model.botsError {
                botsErrorState(error)
            } else if model.connection.isLive, model.rosterAnswered {
                noBotsState
            } else if model.connection.isLive {
                // The socket is up and the roster never arrived: the deadline's path. Saying "no
                // bots found" here would blame the host for a question it has not answered.
                awaitingRosterState
            } else {
                notConnectedState
            }
        } else {
            SidebarBotList(model: model,
                           store: store,
                           showsHiddenBots: $showsHiddenBots,
                           query: searchQuery,
                           onClearQuery: { searchQuery = "" },
                           fillsAvailableHeight: true,
                           onOpenRoom: { room in model.openRoom(room) },
                           onDeleteRoom: { pendingRoomDelete = $0 },
                           onRenameRoom: { room in
                               // Open it first: the field lives in the room, and a name is easier
                               // to edit with the conversation it belongs to on screen.
                               model.openRoom(room)
                               model.requestRename(room.id)
                           },
                           onOpenHit: openHit,
                           highlighted: searchSelection.highlighted)
        }
    }

    // MARK: Empty states

    private var unpairedState: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("NO HOST")
                .padding(.horizontal, 8)
            Text("Sign in to your Dunebot host to list its bots. Nothing is sent until you do.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            DuneButton("Sign in…", systemImage: "person.crop.circle", kind: .secondary, size: .small) {
                store.isSignInSheetPresented = true
            }
            .padding(.horizontal, 8)
        }
        .padding(.top, 8)
    }

    /// Paired with a host that has not answered — say so instead of "no bots", which would blame the
    /// host for a socket that was never opened. The name in every sentence is the **paired host**:
    /// a host with no engine is a normal host, and its relay socket is not a thing this app needs.
    private var notConnectedState: some View {
        VStack(alignment: .leading, spacing: 8) {
            // A launch that is dialling is not a host that is down: the caption is the difference
            // between "wait a second" and "go and find your token". `.connecting` now means the host
            // itself has not answered health yet, never that the engine's socket is still dialling.
            SectionCaption(model.connection == .connecting ? "CONNECTING" : "CAN'T REACH THE HOST")
                .padding(.horizontal, 8)
            Text(model.connection == .connecting
                 ? "Reaching \(host)…"
                 : "\(host) isn't answering. Check that it is reachable, then try again.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            DuneButton(model.connection == .connecting ? "Connecting…" : "Try again",
                          systemImage: "arrow.clockwise",
                          kind: .secondary,
                          size: .small,
                          isBusy: model.connection == .connecting) {
                Task { await store.reconnect() }
            }
            .padding(.horizontal, 8)
        }
        .padding(.top, 8)
    }

    /// The host is paired and reachable. Its name, never the engine's.
    private var host: String { store.pairing?.displayHost ?? model.hostName }

    /// The host answered and named no bots. This is a state the user can act on in this window — a
    /// provider signed in under Settings, then the ＋ — not a failure to retry forever, so it says
    /// what happened and offers one refresh rather than a spinner.
    private var noBotsState: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("NO BOTS YET")
                .padding(.horizontal, 8)
            Text("No bots yet")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            Text("Sign in to an agent runtime in Settings → Agent runtimes, then create your first bot from the + menu.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            DuneButton("Check again",
                          systemImage: "arrow.clockwise",
                          kind: .secondary,
                          size: .small) {
                Task { await store.loadBots() }
            }
            .padding(.horizontal, 8)
        }
        .padding(.top, 8)
    }

    /// Connected, but the roster never came back — the launch gate's deadline path.
    ///
    /// This is not a loading state: the launch screen had the loading window and gave up on it, so
    /// what is left is a fact ("the host has not listed its bots") and the one action that re-asks.
    private var awaitingRosterState: some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("WAITING FOR THE HOST")
                .padding(.horizontal, 8)
            Text("The host's connection is up, but it has not listed its bots.")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            Text("Ask it again — a host that is still starting up will answer on the second try.")
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            DuneButton("Ask again",
                          systemImage: "arrow.clockwise",
                          kind: .secondary,
                          size: .small) {
                Task { await store.loadBots() }
            }
            .padding(.horizontal, 8)
        }
        .padding(.top, 8)
    }

    /// `profiles.list` failed. Say which call failed and what it said, plus one retry.
    private func botsErrorState(_ message: String) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            SectionCaption("BOTS UNAVAILABLE")
                .padding(.horizontal, 8)
            Text("Could not list this host's bots.")
                .font(TypeScale.font(Tokens.textSM, weight: .medium))
                .foregroundStyle(Tokens.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            Text(message)
                .font(TypeScale.font(Tokens.textSM))
                .foregroundStyle(Tokens.textMuted)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.horizontal, 8)
            DuneButton("Try again",
                          systemImage: "arrow.clockwise",
                          kind: .secondary,
                          size: .small,
                          isDisabled: !model.connection.isLive) {
                Task { await store.loadBots() }
            }
            .padding(.horizontal, 8)
        }
        .padding(.top, 8)
    }
}

// MARK: - Previews

private struct BotSidebarPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        BotSidebarView(model: store.model, store: store)
            .frame(width: Geometry.sidebarDefault, height: 640)
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

private struct BotSidebarEmptyPreview: View {
    @StateObject private var store = PreviewWorkspace.store(.empty)

    var body: some View {
        BotSidebarView(model: store.model, store: store)
            .frame(width: Geometry.sidebarDefault, height: 640)
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

private struct BotSidebarFloorPreview: View {
    @StateObject private var store = PreviewWorkspace.store()

    var body: some View {
        // The panel at its 200 pt floor: the bell and the ＋ above, the floor bar below, the rows
        // between them.
        BotSidebarView(model: store.model, store: store)
            .frame(width: WorkspaceStore.sidebarFloor, height: 640)
            .task { await store.attachPreviewHost() }
            .preferredColorScheme(.dark)
    }
}

#if DEBUG
#Preview("Bot panel") {
    BotSidebarPreview()
}
#endif

#if DEBUG
#Preview("Bot panel · no bots") {
    BotSidebarEmptyPreview()
}
#endif

#if DEBUG
#Preview("Bot panel · 200 pt floor") {
    BotSidebarFloorPreview()
}
#endif

/// The ＋'s menu: an `NSMenu` built where AppKit can drive it, one glyph per row.
///
/// It is the target of every item and lives exactly as long as `popUp` tracks the pointer; without
/// that retention the items' actions would fire into a deallocated object.
@MainActor
final class AddMenuRouter: NSObject {
    var addBot: () -> Void = {}
    var startGroupChat: () -> Void = {}
    var manageBots: () -> Void = {}
    var newCategory: () -> Void = {}
    var toggleHidden: () -> Void = {}
    var markAllRead: () -> Void = {}

    private enum Verb: Int {
        case addBot, startGroupChat, manageBots, newCategory, hidden, markAllRead
    }

    func menu(showsHidden: Bool, hasUnread: Bool) -> NSMenu {
        let menu = NSMenu(title: "Bot list")
        // We decide what is enabled: an item whose verb is live must not be greyed because AppKit
        // could not see a responder chain.
        menu.autoenablesItems = false
        add(menu, .addBot, "Add bot…", "plus.circle")
        add(menu, .startGroupChat, "Start group chat…", "person.3")
        add(menu, .manageBots, "Manage bots…", "slider.horizontal.3")
        menu.addItem(.separator())
        add(menu, .newCategory, "New category…", "folder.badge.plus")
        menu.addItem(.separator())
        let hidden = add(menu, .hidden, "Show hidden bots", showsHidden ? "checkmark" : nil)
        hidden.state = showsHidden ? .on : .off
        menu.addItem(.separator())
        let read = add(menu, .markAllRead, "Mark all as read", "checkmark.circle")
        read.isEnabled = hasUnread
        return menu
    }

    /// The only place an `NSMenuItem` is created, so the glyph is never left to a style that drops it.
    @discardableResult
    private func add(_ menu: NSMenu, _ verb: Verb, _ title: String, _ symbol: String?) -> NSMenuItem {
        let item = NSMenuItem(title: title, action: #selector(run(_:)), keyEquivalent: "")
        item.target = self
        item.tag = verb.rawValue
        item.isEnabled = true
        if let symbol {
            item.image = NSImage(systemSymbolName: symbol, accessibilityDescription: title)
        }
        menu.addItem(item)
        return item
    }

    @objc private func run(_ sender: NSMenuItem) {
        switch Verb(rawValue: sender.tag) {
        case .addBot: addBot()
        case .startGroupChat: startGroupChat()
        case .manageBots: manageBots()
        case .newCategory: newCategory()
        case .hidden: toggleHidden()
        case .markAllRead: markAllRead()
        case nil: break
        }
    }
}
