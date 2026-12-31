import SwiftUI
import UniformTypeIdentifiers
import DuneKit
#if canImport(AVFoundation)
import AVFoundation
#endif
#if os(macOS)
import AppKit
#else
import PhotosUI
import UIKit
#endif

/// Group chats, written once for both apps.
///
/// A group chat is a **hosted Dunebot room**: the host owns the roster and a monotonic log, and its
/// driver decides which members answer. The app is a reader of that log plus a composer — so the
/// transcript here is rendered from `seq`-ordered events, not from anything this client assembles.
/// That is why a bot answering another bot shows up without the owner doing anything: it was never
/// this app's message to route.

// MARK: - Start

/// Pick a name and 2–6 bots.
public struct StartGroupChatSheet: View {
    private let bots: [Bot]
    private let icons: [String: BotFaceChoice]
    private let onCreate: (String, [String]) async throws -> RoomSummary
    private let onCreated: (RoomSummary) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var picked: [String] = []
    @State private var busy = false
    @State private var failure: String?
    @State private var createTask: Task<Void, Never>?

    public init(bots: [Bot], icons: [String: BotFaceChoice],
                onCreate: @escaping (String, [String]) async throws -> RoomSummary,
                onCreated: @escaping (RoomSummary) -> Void) {
        self.bots = bots
        self.icons = icons
        self.onCreate = onCreate
        self.onCreated = onCreated
    }

    public var body: some View {
        NavigationStack {
            VStack(spacing: 0) {
                TextField("Name the group (optional)", text: $name)
                    .font(TypeScale.font(TypeScale.md))
                    .padding(12)
                    .background(Tokens.surface)
                    .clipShape(RoundedRectangle(cornerRadius: 8))
                    .padding(16)

                HStack {
                    Text("WHO IS IN IT")
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .foregroundStyle(Tokens.textMuted)
                    Spacer()
                    Text("\(picked.count) of 2–6")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(picked.count >= 2 ? Tokens.textMuted : Tokens.warning)
                }
                .padding(.horizontal, 18)
                .padding(.bottom, 6)

                ScrollView {
                    LazyVStack(spacing: 2) {
                        ForEach(bots) { bot in
                            memberRow(bot)
                        }
                    }
                    .padding(.horizontal, 12)
                }

                if let failure {
                    Text(failure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.danger)
                        .padding(.horizontal, 18)
                        .padding(.bottom, 6)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .background(Tokens.canvas)
            .navigationTitle("New group chat")
            .inlineSheetTitle()
            .sheetSizing(minWidth: 420, minHeight: 520)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") {
                        createTask?.cancel()
                        createTask = nil
                        dismiss()
                    }
                    .duneFocusQuiet()
                }
                ToolbarItem(placement: .confirmationAction) {
                    if busy { ProgressView() } else {
                        Button("Start") {
                            guard !busy else { return }
                            createTask = Task { await create() }
                        }
                        .disabled(!(2...6).contains(picked.count))
                        .duneFocusQuiet()
                    }
                }
            }
        }
    }

    private func memberRow(_ bot: Bot) -> some View {
        let isPicked = picked.contains(bot.id)
        return Button {
            if isPicked { picked.removeAll { $0 == bot.id } }
            else if picked.count < 6 { picked.append(bot.id) }
        } label: {
            HStack(spacing: 10) {
                BotAvatarView(identity: bot.id, color: icons[bot.id]?.raw, activity: .idle, size: 30, animates: false)
                VStack(alignment: .leading, spacing: 1) {
                    Text(bot.displayName)
                        .font(TypeScale.font(TypeScale.md, weight: .medium))
                        .foregroundStyle(Tokens.textPrimary)
                    if let described = bot.description, !described.isEmpty {
                        Text(described)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textTertiary)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 6)
                Image(systemName: isPicked ? "checkmark.circle.fill" : "circle")
                    .foregroundStyle(isPicked ? Tokens.accent : Tokens.textTertiary)
            }
            .padding(.horizontal, 8)
            .padding(.vertical, 7)
            .background(isPicked ? Tokens.accentSoft : Color.clear)
            .clipShape(RoundedRectangle(cornerRadius: 8))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
    }

    private func create() async {
        guard !busy else { return }
        busy = true
        failure = nil
        defer { busy = false; createTask = nil }
        do {
            let room = try await onCreate(name.trimmingCharacters(in: .whitespacesAndNewlines), picked)
            guard !Task.isCancelled else { return }
            dismiss()
            onCreated(room)
        } catch is CancellationError {
            return
        } catch {
            guard !Task.isCancelled else { return }
            failure = error.localizedDescription
        }
    }
}

// MARK: - List

/// The rooms this host already has.
public struct GroupChatsSheet: View {
    private let load: () async throws -> [RoomSummary]
    private let onOpen: (RoomSummary) -> Void
    private let onNew: () -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var rooms: [RoomSummary] = []
    @State private var loading = true
    @State private var failure: String?
    @State private var reloadToken = 0

    public init(load: @escaping () async throws -> [RoomSummary],
                onOpen: @escaping (RoomSummary) -> Void,
                onNew: @escaping () -> Void) {
        self.load = load
        self.onOpen = onOpen
        self.onNew = onNew
    }

    public var body: some View {
        NavigationStack {
            Group {
                if loading && rooms.isEmpty {
                    ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if let failure, rooms.isEmpty {
                    VStack(spacing: 10) {
                        Image(systemName: "exclamationmark.triangle")
                            .font(.system(size: 24))
                            .foregroundStyle(Tokens.warning)
                        Text("Could not load group chats")
                            .font(TypeScale.font(TypeScale.lg, weight: .medium))
                            .foregroundStyle(Tokens.textPrimary)
                        Text(failure)
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .multilineTextAlignment(.center)
                            .padding(.horizontal, 28)
                        Button("Retry now") { reloadToken += 1 }
                            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                            .duneFocusQuiet()
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else if rooms.isEmpty {
                    VStack(spacing: 10) {
                        Image(systemName: "person.3")
                            .font(.system(size: 24))
                            .foregroundStyle(Tokens.textTertiary)
                        Text("No group chats yet")
                            .font(TypeScale.font(TypeScale.lg, weight: .medium))
                            .foregroundStyle(Tokens.textPrimary)
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                } else {
                    if let failure {
                        HStack(spacing: 6) {
                            Text(failure)
                                .font(TypeScale.font(TypeScale.caption))
                                .foregroundStyle(Tokens.textMuted)
                            Spacer(minLength: 4)
                            Button("Retry now") { reloadToken += 1 }
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .duneFocusQuiet()
                        }
                        .padding(.horizontal, 16)
                        .padding(.vertical, 6)
                    }
                    List(rooms) { room in
                        Button {
                            dismiss()
                            onOpen(room)
                        } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                Text(room.name)
                                    .font(TypeScale.font(TypeScale.md, weight: .medium))
                                    .foregroundStyle(Tokens.textPrimary)
                                Text(room.members.map(\.displayName).joined(separator: ", "))
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textTertiary)
                                    .lineLimit(1)
                                if let at = room.updatedAt {
                                    Text(RelativeTime.stamp(at))
                                        .font(TypeScale.font(TypeScale.micro))
                                        .foregroundStyle(Tokens.textTertiary)
                                }
                            }
                            .padding(.vertical, 2)
                        }
                        .buttonStyle(.plain)
                        // Same three lines the phone's list needs: a `.plain` List otherwise draws
                        // its own (black, in dark mode) cell background and separators over the
                        // app's canvas.
                        .listRowBackground(Tokens.canvas)
                        .listRowSeparator(.hidden)
                        .duneFocusQuiet()
                    }
                    .listStyle(.plain)
                    .scrollContentBackground(.hidden)
                }
            }
            .background(Tokens.canvas)
            .navigationTitle("Group chats")
            .inlineSheetTitle()
            .sheetSizing()
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Done") { dismiss() }.duneFocusQuiet() }
                ToolbarItem(placement: .primaryAction) {
                    Button { dismiss(); onNew() } label: { Label("New", systemImage: "plus") }
                    .duneFocusQuiet()
                }
            }
            .task(id: reloadToken) {
                loading = rooms.isEmpty
                do {
                    let loaded = try await load()
                    guard !Task.isCancelled else { return }
                    rooms = loaded
                    failure = nil
                } catch is CancellationError {
                    return
                } catch {
                    guard !Task.isCancelled else { return }
                    failure = error.localizedDescription
                }
                loading = false
            }
        }
    }
}

// MARK: - Room

/// One room's conversation.
///
/// Polls `groups.log` after the highest `seq` it has instead of holding a socket: the host's log is
/// monotonic, so a delta is cheap, and a dropped poll costs nothing but a slightly later line. The
/// alternative — keeping a second websocket open inside the chat — would compete with the
/// conversation socket for the same ticket machinery.
public struct RoomChatView: View {
    #if os(macOS) && canImport(AVFoundation)
    /// The Mac reads locally: it has no server-side voice path and no ringer switch to mute it.
    private static let speaker = AVSpeechSynthesizer()
    #endif

    /// Where the room is drawn. The chat is the same in all three; only the chrome differs — a sheet
    /// needs its own navigation bar to have a Close button, a pushed screen borrows the stack's, and
    /// the Mac's conversation pane has no navigation bar at all.
    public enum Presentation { case sheet, pushed, pane }

    private let room: RoomSummary
    private let presentation: Presentation
    private let icons: [String: BotFaceChoice]
    private let load: (String, Int?) async throws -> RoomPage
    private let loadOlder: ((String, Int) async throws -> RoomPage)?
    private let loadCached: ((String) async -> (page: RoomPage, savedAt: Date)?)?
    private let storeCached: ((String, RoomPage) async -> Void)?
    private let send: (String, String, [RoomAttachment]) async throws -> Void
    private let sendIdentified: ((String, String, String) async throws -> Void)?
    private let uploadAttachment: ((String, String, String, String, Data) async throws -> RoomUploadReceipt)?
    private let sendWithAttachmentIDs: ((String, String, String, [String]) async throws -> Void)?
    private let statusLookup: ((String, String) async throws -> RoomSendStatus)?
    private let downloadAttachment: ((String, String) async throws -> Data)?
    private let draftFilesRoot: URL?
    private let storageScope: String
    /// Called after the newest message arrives, so the list row behind this window keeps up.
    private let onActivity: (() -> Void)?
    /// The room's high-water `seq`, reported whenever it moves. The model turns it into the
    /// device's read mark, which is what keeps a room you are looking at from badging itself.
    private let onLatestSeq: ((Int) -> Void)?
    /// Only the pane uses this: outside a sheet there is nothing for `dismiss()` to dismiss.
    private let onClose: (() -> Void)?
    /// The pane's own chrome, the same verbs the Mac puts on a bot's header.
    private let sidebarHidden: Bool
    private let onToggleSidebar: (() -> Void)?
    private let onDelete: (() -> Void)?
    /// Renaming happens in the room, not in a sheet: a sheet raised from the list competed with
    /// the list's own presentations and never appeared on either platform.
    private let onRename: ((String) async throws -> Void)?
    /// The room the list's long-press menu asked to rename, by id. Rename has exactly one entry
    /// point — the row's context menu — so the room carries no Rename button; the menu names a
    /// room, this room sees its own id and opens its name field. The view clears it when consumed.
    private let renameSignal: Binding<String?>
    /// Read a message out loud. Supplied by the phone (the host's TTS, through the same audio
    /// session a conversation uses); absent on the Mac, which speaks locally.
    private let speak: ((String) async throws -> Void)?
    /// A message body drawn by the platform's own markdown renderer — the same one a conversation
    /// uses, so a room's reply is bold, tabular and code-highlighted exactly like a chat reply
    /// instead of showing `**stars**` and pipe characters.
    private let markdown: ((String) -> AnyView)?
    /// ⌘R from the shell, as a number: a changed value means "read the room again".
    private let refreshSignal: Int

    @Environment(\.dismiss) private var dismiss
    /// What the host stores for each bot's face, injected once at each app's root. A room needs it
    /// for the same reason a list row does: the speaker's colour is its avatar's, not only the one
    /// `icons` remembers.
    @Environment(\.botAvatars) private var avatarLibrary
    @StateObject private var session: RoomChatSession
    @State private var failure: String?
    @State private var mentionQuery: String?
    @State private var speakingSeq: Int?
    @State private var readTask: Task<Void, Never>?
    @State private var reactionMap: [String: String] = [:]
    @State private var viewportHeight: CGFloat = 0
    @State private var contentBottomY: CGFloat = 0
    @State private var nearBottom = true
    @State private var hasNewBelow = false
    @State private var pendingFilesUnsupported = false
    @State private var viewerAttachment: RoomAttachmentDescriptor?
    @Environment(\.scenePhase) private var scenePhase

    @State private var findOpen = false
    @State private var showingImporter = false
    @State private var editingName = false
    @State private var nameDraft = ""
    @State private var title = ""
    @State private var renameFailure: String?
    #if os(iOS)
    /// The phone attaches the way the phone does: a picture from the library, or any file.
    @State private var showingAttachOptions = false
    @State private var showingPhotos = false
    @State private var photoItem: PhotosPickerItem?
    #endif
    @State private var findQuery = ""
    /// One reaction per message, kept on the device like a conversation's: the host's room log has
    /// no reaction verb, so claiming to store it on the host would be a lie.
    @AppStorage("room.messageReactions.v1") private var storedReactions = "{}"
    /// Which message the reaction popover is open for.
    @State private var reactingSeq: Int?
    private static let reactionEmoji = ["👍", "❤️", "😂", "😮", "😢", "🎉"]

    @MainActor
    public init(room: RoomSummary, icons: [String: BotFaceChoice],
                presentation: Presentation = .sheet,
                load: @escaping (String, Int?) async throws -> RoomPage,
                loadOlder: ((String, Int) async throws -> RoomPage)? = nil,
                loadCached: ((String) async -> (page: RoomPage, savedAt: Date)?)? = nil,
                storeCached: ((String, RoomPage) async -> Void)? = nil,
                send: @escaping (String, String, [RoomAttachment]) async throws -> Void,
                sendIdentified: ((String, String, String) async throws -> Void)? = nil,
                uploadAttachment: ((String, String, String, String, Data) async throws -> RoomUploadReceipt)? = nil,
                sendWithAttachmentIDs: ((String, String, String, [String]) async throws -> Void)? = nil,
                statusLookup: ((String, String) async throws -> RoomSendStatus)? = nil,
                downloadAttachment: ((String, String) async throws -> Data)? = nil,
                draftFilesRoot: URL? = nil,
                storageScope: String = "default",
                onActivity: (() -> Void)? = nil,
                onLatestSeq: ((Int) -> Void)? = nil,
                onClose: (() -> Void)? = nil,
                sidebarHidden: Bool = false,
                onToggleSidebar: (() -> Void)? = nil,
                onDelete: (() -> Void)? = nil,
                onRename: ((String) async throws -> Void)? = nil,
                renameSignal: Binding<String?> = .constant(nil),
                speak: ((String) async throws -> Void)? = nil,
                markdown: ((String) -> AnyView)? = nil,
                refreshSignal: Int = 0) {
        self.room = room
        self.presentation = presentation
        self.icons = icons
        self.load = load
        self.loadOlder = loadOlder
        self.loadCached = loadCached
        self.storeCached = storeCached
        self.send = send
        self.sendIdentified = sendIdentified
        self.uploadAttachment = uploadAttachment
        self.sendWithAttachmentIDs = sendWithAttachmentIDs
        self.statusLookup = statusLookup
        self.downloadAttachment = downloadAttachment
        self.draftFilesRoot = draftFilesRoot
        self.storageScope = storageScope
        let roomID = room.id
        let scope = storageScope
        let oldSend = send
        let idSend = sendIdentified
        let older = loadOlder
        let cachedLoad = loadCached
        let cachedStore = storeCached
        _session = StateObject(wrappedValue: RoomChatSession(
            roomID: roomID,
            scope: scope,
            supportsAttachments: room.supportsAttachments,
            readOnly: room.disbanded,
            load: { id, since, before, _ in
                if let before, let older { return try await older(id, before) }
                return try await load(id, since)
            },
            loadOlder: older,
            loadCached: cachedLoad.map { loader in { await loader(roomID) } },
            storeCache: cachedStore.map { storer in { page in await storer(roomID, page) } },
            send: { id, text, eventID in
                if let idSend { try await idSend(id, text, eventID) }
                else { try await oldSend(id, text, []) }
            },
            uploadAttachment: uploadAttachment,
            sendWithAttachmentIDs: sendWithAttachmentIDs,
            statusLookup: statusLookup,
            downloadAttachment: downloadAttachment,
            draftFilesRoot: draftFilesRoot,
            memberNames: room.members.map(\.profile),
            onLatestSeq: onLatestSeq,
            onActivity: onActivity))
        self.onActivity = onActivity
        self.onLatestSeq = onLatestSeq
        self.onClose = onClose
        self.sidebarHidden = sidebarHidden
        self.onToggleSidebar = onToggleSidebar
        self.onDelete = onDelete
        self.onRename = onRename
        self.renameSignal = renameSignal
        self.speak = speak
        self.markdown = markdown
        self.refreshSignal = refreshSignal
    }

    public var body: some View {
        chrome
            // A long press on the row names this room: open with the field up, or flip to it if
            // the room is already the one on screen (the Mac's sidebar can name the open room).
            .onAppear {
                consumeRenameSignal()
                loadReactions()
            }
            .onDisappear {
                readTask?.cancel()
                readTask = nil
                speakingSeq = nil
            }
            .onChange(of: renameSignal.wrappedValue) { _, _ in consumeRenameSignal() }
    }

    /// Start the inline rename when the list asked for *this* room, then clear the request so a
    /// second visit does not reopen the field.
    private func consumeRenameSignal() {
        guard onRename != nil, renameSignal.wrappedValue == room.id else { return }
        nameDraft = title.isEmpty ? room.name : title
        renameFailure = nil
        editingName = true
        renameSignal.wrappedValue = nil
    }

    /// iOS 26 uses one native scroll-edge bar for title, roster and transient controls.
    /// The old system navigation bar and separate backdrop are retained on earlier iOS and macOS.
    private var usesNativeRoomEdge: Bool {
        #if os(iOS)
        if #available(iOS 26.0, *) {
            switch presentation {
            case .pushed, .sheet: return true
            case .pane: return false
            }
        }
        #endif
        return false
    }

    @ViewBuilder
    private var chrome: some View {
        #if os(iOS)
        if #available(iOS 26.0, *), usesNativeRoomEdge {
            switch presentation {
            case .pushed:
                core
                    .toolbar(.hidden, for: .navigationBar)
            case .sheet:
                NavigationStack {
                    core
                        .toolbar(.hidden, for: .navigationBar)
                }
            case .pane:
                legacyChrome
            }
        } else {
            legacyChrome
        }
        #else
        legacyChrome
        #endif
    }

    @ViewBuilder
    private var legacyChrome: some View {
        switch presentation {
        case .sheet:
            NavigationStack {
                core
                    .navigationTitle(room.name)
                    .inlineSheetTitle()
                    .sheetSizing(minWidth: 520, minHeight: 520)
                    .toolbar {
                        ToolbarItem(placement: .cancellationAction) { Button("Close") { dismiss() }.duneFocusQuiet() }
                    }
            }
        case .pushed:
            VStack(spacing: 0) {
                renameBar
                core
            }
            // The stack's own background is the system's, which is black in dark mode: without this
            // the strip above the roster and the keyboard's safe area are off-theme.
            .background(Tokens.canvas)
            .navigationTitle(title.isEmpty ? room.name : title)
            .inlineSheetTitle()
            .toolbar {
                // The same three-dot menu the Mac's pane header carries: a room has verbs, and on
                // the phone the bar was the one place they were missing.
                // `.primaryAction` is the one placement both platforms have; `.topBarTrailing`
                // does not exist on macOS and this file compiles for both.
                ToolbarItem(placement: .primaryAction) {
                    Menu {
                        Button {
                            // The find strip lives at the top of the transcript; asking for it
                            // from the menu is the only way to reach it on the phone.
                            findOpen = true
                        } label: {
                            Label("Search", systemImage: "magnifyingglass")
                        }
                        Button { Task { await session.refresh() } } label: {
                            Label("Refresh", systemImage: "arrow.clockwise")
                        }
                        if let onDelete {
                            Divider()
                            Button(role: .destructive) { onDelete() } label: {
                                Label("Delete chat", systemImage: "trash")
                            }
                        }
                    } label: {
                        Image(systemName: "ellipsis")
                    }
                    .accessibilityLabel("Group chat menu")
                    .duneFocusQuiet()
                }
            }
        case .pane:
            VStack(spacing: 0) {
                paneHeader
                Hairline(color: Tokens.border)
                renameBar
                core
            }
            .background(Tokens.canvas)
        }
    }

    /// The Mac has no navigation bar, so the pane draws its own: the room's name, its bots, a way
    /// out. Cheap, and it means a room and a bot's chat open in exactly the same rectangle.
    private var paneHeader: some View {
        HStack(spacing: 9) {
            if let onToggleSidebar {
                DuneIconButton(sidebarHidden ? "sidebar.leading" : "sidebar.left",
                                  label: sidebarHidden ? "Show the bot panel" : "Hide the bot panel",
                                  size: .small) {
                    onToggleSidebar()
                }
            }

            // The room's faces, not one bot's: this is the header's answer to "who is here".
            // One stack for both heads, so the plate behind a face is decided in one place.
            StackedBotFaces(faces: room.members.prefix(3).map {
                                StackedBotFaces.Face(id: $0.profile, color: icons[$0.profile]?.raw)
                            },
                            size: 24,
                            spacing: -7)

            VStack(alignment: .leading, spacing: 1) {
                Text(title.isEmpty ? room.name : title)
                    .font(TypeScale.font(TypeScale.lg, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                Text(subtitle)
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textTertiary)
                    .lineLimit(1)
            }

            Spacer(minLength: 8)

            if session.sending {
                StatusChip("sending", tone: .success, showsDot: true, size: .small)
            }

            DuneIconButton(findOpen ? "xmark" : "magnifyingglass",
                              label: findOpen ? "Close the find field" : "Find in this group chat",
                              size: .small) {
                findOpen.toggle()
                if !findOpen { findQuery = "" }
            }

            Menu {
                Button("Refresh") { Task { await session.refresh() } }
                if let onDelete {
                    Divider()
                    Button("Delete group chat…", role: .destructive) { onDelete() }
                }
            } label: {
                Image(systemName: "ellipsis")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Tokens.textMuted)
                    .frame(width: 22, height: 22)
            }
            .menuStyle(.borderlessButton)
            .menuIndicator(.hidden)
            .fixedSize()
            .duneFocusQuiet()
        }
        .padding(.horizontal, 14)
        .frame(height: 48, alignment: .leading)
        .background(Tokens.canvas)
    }

    /// "3 bots · 12 messages" — the two facts a room's header can know without asking the host.
    private var subtitle: String {
        let bots = room.members.count == 1 ? "1 bot" : "\(room.members.count) bots"
        let said = session.messages.filter { $0.isBot }.count
        guard said > 0 else { return bots }
        return "\(bots) · \(said) repl\(said == 1 ? "y" : "ies")"
    }

    /// The rename field, inline: no sheet, no alert, nothing to fail to present.
    @ViewBuilder
    private var renameBar: some View {
        if editingName {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 8) {
                    TextField("Group chat name", text: $nameDraft)
                        .font(TypeScale.font(TypeScale.md))
                        .textFieldStyle(.plain)
                        .onSubmit { Task { await commitRename() } }
                    Button("Save") { Task { await commitRename() } }
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .buttonStyle(.plain)
                        .foregroundStyle(Tokens.accentText)
                        .duneFocusQuiet()
                    Button("Cancel") { editingName = false; renameFailure = nil }
                        .font(TypeScale.font(TypeScale.caption))
                        .buttonStyle(.plain)
                        .foregroundStyle(Tokens.textTertiary)
                        .duneFocusQuiet()
                }
                if let renameFailure {
                    Text(renameFailure)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.danger)
                        .lineLimit(2)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 7)
            .background(Tokens.surface)
            #if os(iOS)
            .background(ComposerGestureRegion().allowsHitTesting(false))
            #endif
            Hairline(color: Tokens.border)
        }
    }

    private func commitRename() async {
        let wanted = nameDraft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !wanted.isEmpty, let onRename else { editingName = false; return }
        do {
            try await onRename(wanted)
            title = wanted
            editingName = false
            renameFailure = nil
        } catch {
            renameFailure = error.localizedDescription
        }
    }

    @ViewBuilder
    private var roomFindBar: some View {
        if findOpen {
            HStack(spacing: 6) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 11))
                    .foregroundStyle(Tokens.textTertiary)
                TextField("Find in this group chat", text: $findQuery)
                    .font(TypeScale.font(TypeScale.sm))
                    .textFieldStyle(.plain)
                Text("\(visibleMessages.count) of \(session.messages.count) loaded")
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textTertiary)
                    .monospacedDigit()
            }
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.vertical, 7)
            #if os(iOS)
            .background(ComposerGestureRegion().allowsHitTesting(false))
            #endif
            Hairline(color: Tokens.border)
        }
    }

    @ViewBuilder
    private var roomReadOnlyBar: some View {
        if session.readOnly {
            HStack(spacing: 6) {
                Image(systemName: "lock.fill")
                    .font(.system(size: 10))
                Text("This group was disbanded. History stays readable; sending is disabled.")
                    .font(TypeScale.font(TypeScale.caption))
                Spacer(minLength: 0)
            }
            .foregroundStyle(Tokens.textMuted)
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.vertical, 7)
            .background(Tokens.surface)
        }
    }

    #if os(iOS)
    private var nativeRoomIsSheet: Bool {
        if case .sheet = presentation { return true }
        return false
    }

    /// Single interactive native top bar. No opaque backing, separator, gradient or
    /// captured transcript: the system extends its scroll-edge effect over the status area.
    private var nativeRoomHeader: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Button {
                    dismiss()
                } label: {
                    Image(systemName: nativeRoomIsSheet ? "xmark" : "chevron.left")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .frame(width: 44, height: 44)
                        .duneGlass(Circle(), interactive: true)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(nativeRoomIsSheet ? "Close group chat" : "Back to the bots")
                .accessibilityIdentifier("roomBackButton")
                .duneFocusQuiet()

                Text(title.isEmpty ? room.name : title)
                    .font(TypeScale.font(Tokens.chatHeaderTitle, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .lineLimit(1)
                    .truncationMode(.tail)
                    .frame(maxWidth: .infinity)
                    .accessibilityAddTraits(.isHeader)

                Menu {
                    Button {
                        findOpen.toggle()
                        if !findOpen { findQuery = "" }
                    } label: {
                        Label(findOpen ? "Close search" : "Search", systemImage: "magnifyingglass")
                    }
                    Button { Task { await session.refresh() } } label: {
                        Label("Refresh", systemImage: "arrow.clockwise")
                    }
                    if let onDelete {
                        Divider()
                        Button(role: .destructive) { onDelete() } label: {
                            Label("Delete chat", systemImage: "trash")
                        }
                    }
                } label: {
                    Image(systemName: "ellipsis")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundStyle(Tokens.textPrimary)
                        .frame(width: 44, height: 44)
                        .duneGlass(Circle(), interactive: true)
                        .contentShape(Circle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Group chat menu")
                .duneFocusQuiet()
            }
            .padding(.horizontal, 12)
            .padding(.top, 4)
            roster
            renameBar
            roomFindBar
            roomReadOnlyBar
        }
    }
    #endif

    /// Older systems keep the existing floating roster. On iOS 26 the scroll view itself
    /// owns the header and its safe-area geometry, while the composer remains unchanged.
    private var core: some View {
        VStack(spacing: 0) {
            Group {
                if usesNativeRoomEdge {
                    transcript
                } else {
                    roomFindBar
                    roomReadOnlyBar
                    ZStack(alignment: .top) {
                        transcript
                        #if os(iOS)
                        ProgressiveHeaderBackdrop()
                            .frame(height: Geometry.roomHeaderFade + 16)
                            .frame(maxWidth: .infinity)
                            .allowsHitTesting(false)
                            .accessibilityHidden(true)
                        #endif
                        roster
                    }
                }
            }
            // Tapping the room outside the '+ ' card dismisses it; the composer stays above
            // this catcher so the card, buttons and field remain tappable.
            .overlay {
                #if os(iOS)
                if showingAttachOptions {
                    Color.clear
                        .contentShape(Rectangle())
                        .onTapGesture {
                            withAnimation(.easeOut(duration: 0.16)) { showingAttachOptions = false }
                        }
                        .accessibilityHidden(true)
                }
                #endif
            }

            Hairline(color: Tokens.border)
            composer
        }
        .background(Tokens.canvas)
        #if os(iOS)
        .photosPicker(isPresented: $showingPhotos, selection: $photoItem, matching: .images)
        .onChange(of: photoItem) { _, item in
            guard let item else { return }
            photoItem = nil
            guard room.supportsAttachments, !session.readOnly else {
                failure = RoomFailure.unsupportedAttachments.localizedDescription
                return
            }
            Task {
                do {
                    if let data = try await item.loadTransferable(type: Data.self) {
                        let ext = item.supportedContentTypes.compactMap { $0.preferredFilenameExtension }.first
                            ?? "heic"
                        let raw = RoomAttachment(name: "photo-\(UUID().uuidString.prefix(8).lowercased()).\(ext)",
                                                 data: data, isImage: true)
                        await ingest([raw])
                    } else {
                        failure = "The picked photo could not be read."
                    }
                } catch {
                    failure = "The picked photo could not be read: \(error.localizedDescription)"
                }
            }
        }
        #endif
        .fileImporter(isPresented: $showingImporter,
                      allowedContentTypes: [.item],
                      allowsMultipleSelection: true) { result in
            switch result {
            case .success(let urls):
                guard room.supportsAttachments, !session.readOnly else {
                    failure = RoomFailure.unsupportedAttachments.localizedDescription
                    return
                }
                Task { await loadFiles(urls) }
            case .failure(let error):
                failure = "File picker: \(error.localizedDescription)"
            }
        }
        .task { await session.run() }
        .task(id: refreshSignal) {
            if refreshSignal > 0 { await session.refresh() }
        }
        .onChange(of: scenePhase) { _, phase in
            session.setActive(phase == .active)
        }
        .sheet(item: $viewerAttachment) { attachment in
            RoomAttachmentViewer(descriptor: attachment,
                                 url: session.attachmentURLs[attachment.id])
        }
    }

    private static let maxAttachmentBytes = 24 * 1024 * 1024
    private static let maxAttachmentFiles = 4

    /// Who is in the room, always visible: a group chat's whole point is that several bots answer.
    private var roster: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 10) {
                ForEach(room.members) { member in
                    HStack(spacing: 5) {
                        BotAvatarView(identity: member.profile, color: icons[member.profile]?.raw,
                                      activity: .idle, size: 20, animates: false)
                        Text("@\(member.mention)")
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textSecondary)
                    }
                }
            }
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.vertical, 7)
        }
    }

    private var transcript: some View {
        GeometryReader { outer in
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        if session.hasOlder {
                            Button {
                                Task { @MainActor in
                                    let anchor = session.messages.first?.seq
                                    await session.loadOlder()
                                    if let anchor {
                                        await Task.yield()
                                        proxy.scrollTo(anchor, anchor: .top)
                                    }
                                }
                            } label: {
                                if session.loadingOlder { ProgressView().controlSize(.small) }
                                else { Text("Load earlier messages") }
                            }
                            .font(TypeScale.font(TypeScale.caption))
                            .frame(maxWidth: .infinity)
                            .duneFocusQuiet()
                        }
                        if let cachedAt = session.cachedAt, session.failure != nil {
                            HStack(spacing: 6) {
                                Image(systemName: "wifi.slash")
                                Text("Showing saved messages from \(RelativeTime.stamp(cachedAt))")
                                Spacer(minLength: 4)
                                Button("Retry now") { Task { await session.refresh() } }
                                    .foregroundStyle(Tokens.accentText)
                                    .duneFocusQuiet()
                            }
                            .font(TypeScale.font(TypeScale.caption))
                            .foregroundStyle(Tokens.textMuted)
                            .padding(.horizontal, 4)
                        }
                        if session.loading && session.messages.isEmpty {
                            ProgressView().frame(maxWidth: .infinity).padding(.top, 30)
                        } else if session.messages.isEmpty {
                            if let failure {
                                VStack(spacing: 8) {
                                    Image(systemName: "exclamationmark.triangle")
                                        .foregroundStyle(Tokens.warning)
                                    Text("Could not load this group")
                                        .font(TypeScale.font(TypeScale.md, weight: .medium))
                                        .foregroundStyle(Tokens.textPrimary)
                                    Text(failure)
                                        .font(TypeScale.font(TypeScale.caption))
                                        .foregroundStyle(Tokens.textMuted)
                                        .multilineTextAlignment(.center)
                                    Button("Retry now") { Task { await session.refresh() } }
                                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                        .duneFocusQuiet()
                                }
                                .frame(maxWidth: .infinity)
                                .padding(.top, 28)
                            } else {
                                Text("No messages yet. Say hello to the group.")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textTertiary)
                                    .frame(maxWidth: .infinity)
                                    .padding(.top, 30)
                            }
                        }
                        ForEach(visibleMessages) { message in
                            bubble(message)
                                .id(message.seq)
                        }
                        if let gap = session.syncGap {
                            HStack(spacing: 6) {
                                Image(systemName: "exclamationmark.triangle.fill")
                                    .font(.system(size: 10))
                                Text(gap)
                                    .font(TypeScale.font(TypeScale.caption))
                                Spacer(minLength: 4)
                                Button("Retry now") { Task { await session.refresh() } }
                                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                    .duneFocusQuiet()
                            }
                            .foregroundStyle(Tokens.warning)
                            .padding(.horizontal, 4)
                        }
                        if session.sending {
                            HStack(spacing: 6) {
                                ProgressView().controlSize(.small)
                                Text("Sending to the group — waiting for the host (it allows up to 90 s)")
                                    .font(TypeScale.font(TypeScale.caption))
                                    .foregroundStyle(Tokens.textTertiary)
                            }
                            .padding(.horizontal, 4)
                            .id("pending")
                        }
                        Color.clear
                            .frame(height: 1)
                            .background(GeometryReader { geometry in
                                Color.clear.preference(key: RoomBottomPreferenceKey.self,
                                                       value: geometry.frame(in: .named("roomTranscript")).maxY)
                            })
                            .id("roomBottomAnchor")
                    }
                    // The conversation's own gutter, so a room's bubbles start exactly where a bot
                    // chat's do and where this room's composer will.
                    .padding(.horizontal, Geometry.chatGutter)
                    // Inside the scroll view, not outside it: the first row clears the floating
                    // roster, and a row above it scrolls *under* the strip rather than the whole
                    // viewport starting below it.
                    .padding(.top, usesNativeRoomEdge ? 8 : Geometry.roomHeaderFade + 12)
                    .padding(.bottom, 12)
                }
                #if os(iOS)
                .modifier(RoomNativeScrollEdge(enabled: usesNativeRoomEdge, header: nativeRoomHeader))
                #endif
                .coordinateSpace(name: "roomTranscript")
                .onPreferenceChange(RoomBottomPreferenceKey.self) { bottom in
                    contentBottomY = bottom
                    nearBottom = bottom <= viewportHeight + 80
                }
                .onAppear { viewportHeight = outer.size.height }
                .onChange(of: outer.size.height) { _, height in
                    viewportHeight = height
                    nearBottom = contentBottomY <= height + 80
                }
                // Scrolling the transcript puts the keyboard away, the way a conversation does.
                .scrollDismissesKeyboard(.interactively)
                .onChange(of: session.messages.count) { _, _ in
                    // Never yank a reader who is in history or a filtered search to the bottom.
                    if findOpen && !findQuery.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                        return
                    }
                    if nearBottom {
                        scrollToLatest(proxy, animated: true)
                        hasNewBelow = false
                    } else {
                        hasNewBelow = true
                    }
                }
                .onChange(of: session.tailSignal) { _, _ in
                    hasNewBelow = false
                    scrollToLatest(proxy, animated: true)
                }
                .overlay(alignment: .bottomTrailing) {
                    if hasNewBelow {
                        Button {
                            hasNewBelow = false
                            scrollToLatest(proxy, animated: true)
                        } label: {
                            Label("New messages", systemImage: "arrow.down")
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .padding(.horizontal, 10)
                                .padding(.vertical, 7)
                                .background(Capsule().fill(Tokens.surface))
                                .overlay(Capsule().strokeBorder(Tokens.border, lineWidth: 1))
                        }
                        .buttonStyle(.plain)
                        .foregroundStyle(Tokens.accentText)
                        .padding(.trailing, Geometry.chatGutter)
                        .padding(.bottom, 10)
                        .duneFocusQuiet()
                    }
                }
            }
        }
    }

    private func scrollToLatest(_ proxy: ScrollViewProxy, animated: Bool) {
        guard let last = session.messages.last else { return }
        if animated {
            withAnimation(.easeOut(duration: 0.15)) { proxy.scrollTo(last.seq, anchor: .bottom) }
        } else {
            proxy.scrollTo(last.seq, anchor: .bottom)
        }
    }

    /// The find field narrows the transcript without touching what was received: the log keeps
    /// every line, the view shows the matches, so closing the field restores the conversation.
    private var visibleMessages: [RoomMessage] {
        let needle = findQuery.trimmingCharacters(in: .whitespacesAndNewlines)
        guard findOpen, !needle.isEmpty else { return session.messages }
        return session.messages.filter {
            $0.text.localizedCaseInsensitiveContains(needle)
                || $0.speaker.localizedCaseInsensitiveContains(needle)
        }
    }

    private func bubble(_ message: RoomMessage) -> some View {
        if message.isSystem {
            return AnyView(systemBubble(message))
        }
        let mine = message.isOwner
        let speaking = speakingSeq == message.seq
        return AnyView(HStack(alignment: .top, spacing: 6) {
            if mine { Spacer(minLength: 16) }
            if !mine {
                BotAvatarView(identity: message.speaker, color: icons[message.speaker]?.raw,
                              activity: .idle, size: 20, animates: false)
            }
            VStack(alignment: mine ? .trailing : .leading, spacing: 3) {
                if !mine {
                    Text("@\(message.speaker)")
                        .font(TypeScale.font(TypeScale.sm, weight: .semibold))
                        .foregroundStyle(Tokens.textMuted)
                }
                Group {
                    if mine {
                        messageBubble(message.text)
                    } else if let markdown {
                        botBubble(markdown(message.text), tint: botBubbleTint(for: message.speaker))
                    } else {
                        botBubble(
                            Text(message.text)
                                .font(TypeScale.font(TypeScale.chatBody))
                                .lineSpacing(TypeScale.chatLineSpacing)
                                .textSelection(.enabled)
                                .fixedSize(horizontal: false, vertical: true),
                            tint: botBubbleTint(for: message.speaker)
                        )
                    }
                }
                .contextMenu {
                    MessageMenuRow.action("Copy Message", symbol: "doc.on.doc") {
                        copy(message.text)
                    }
                    MessageMenuRow.share(message.text)
                    if mine {
                        MessageMenuRow.action("Edit in Composer", symbol: "pencil") {
                            editInComposer(message)
                        }
                    } else {
                        MessageMenuRow.action("Reply", symbol: "arrowshape.turn.up.left") {
                            insertReply(to: message)
                        }
                    }
                }
                if !message.attachments.isEmpty {
                    attachmentStrip(message.attachments)
                }
                // Under every message: when it was said, and the actions one does with it.
                HStack(spacing: 2) {
                    if let at = message.at {
                        Text(at.formatted(date: .omitted, time: .shortened))
                            .font(.system(size: 10, design: .monospaced))
                            .monospacedDigit()
                            .foregroundStyle(Tokens.textMuted)
                    }
                    messageAction(speaking ? "stop.fill" : "speaker.wave.2",
                                  label: speaking ? "Stop reading aloud" : "Read aloud") {
                        readAloud(message)
                    }
                    messageAction("doc.on.doc", label: "Copy") {
                        copy(message.text)
                    }
                    if !message.isOwner {
                        messageAction("arrowshape.turn.up.left", label: "Reply") {
                            insertReply(to: message)
                        }
                    }
                    messageAction("face.smiling", label: "React") {
                        reactingSeq = message.seq
                    }
                }
                .padding(.top, 1)
                .popover(isPresented: reactingBinding(for: message),
                         attachmentAnchor: .rect(.bounds),
                         arrowEdge: .bottom) {
                    reactionPicker(for: message)
                        .presentationCompactAdaptation(.popover)
                }

                if let emoji = reactionMap[reactionKey(for: message)] {
                    Button {
                        setReaction(emoji, for: message)
                    } label: {
                        Text(emoji)
                            .font(.system(size: 15))
                            .padding(.horizontal, 7)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(Tokens.surface))
                            .overlay(Capsule().strokeBorder(Tokens.border, lineWidth: 1))
                            .frame(minWidth: 44, minHeight: 44)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Remove reaction \(emoji)")
                    .accessibilityHint("Select again to remove this reaction")
                    .duneFocusQuiet()
                }
            }
        })
    }

    /// A host notice (a member failed, a turn timed out): neutral, not a bot, never @mentioned or
    /// counted as a reply.
    /// A manifest chip per attachment; bytes are fetched lazily through the session's loader
    /// (never synchronously in body), with image previews and share when available.
    private func attachmentStrip(_ attachments: [RoomAttachmentDescriptor]) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            ForEach(attachments) { attachment in
                attachmentChip(attachment)
            }
        }
    }

    @ViewBuilder
    private func attachmentChip(_ attachment: RoomAttachmentDescriptor) -> some View {
        let data = session.attachmentData[attachment.id]
        let url = session.attachmentURLs[attachment.id]
        VStack(alignment: .leading, spacing: 4) {
            if let data, attachment.kind == "image", let image = Self.previewImage(data) {
                Button {
                    viewerAttachment = attachment
                } label: {
                    image
                        .resizable()
                        .scaledToFit()
                        .frame(maxWidth: 220, maxHeight: 220)
                        .clipShape(RoundedRectangle(cornerRadius: 10))
                }
                .buttonStyle(.plain)
                .duneFocusQuiet()
                .accessibilityLabel("\(attachment.name), open image preview")
            }
            HStack(spacing: 6) {
                Image(systemName: attachment.kind == "image" ? "photo" : "doc")
                    .font(.system(size: 11))
                Text(attachment.name)
                    .font(TypeScale.font(TypeScale.caption))
                    .lineLimit(1)
                Text(Self.byteLabel(attachment.byteCount))
                    .font(TypeScale.font(TypeScale.micro))
                    .foregroundStyle(Tokens.textTertiary)
                Spacer(minLength: 4)
                if url == nil {
                    Button("Load") {
                        Task { await session.loadAttachment(attachment.id, descriptor: attachment) }
                    }
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .duneFocusQuiet()
                } else {
                    Button("Open") { viewerAttachment = attachment }
                        .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        .duneFocusQuiet()
                    if let url {
                        ShareLink(item: url, preview: SharePreview(attachment.name)) {
                            Text("Share").font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        }
                        .duneFocusQuiet()
                    }
                }
            }
            .foregroundStyle(Tokens.textSecondary)
        }
        .padding(6)
        .background(RoundedRectangle(cornerRadius: 8).fill(Tokens.surface))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Tokens.border, lineWidth: 1))
        .task(id: attachment.id) {
            await session.loadCachedAttachment(attachment.id, descriptor: attachment)
        }
    }

    #if os(iOS)
    private static func previewImage(_ data: Data) -> Image? {
        guard let ui = UIImage(data: data) else { return nil }
        return Image(uiImage: ui)
    }
    #else
    private static func previewImage(_ data: Data) -> Image? {
        guard let ns = NSImage(data: data) else { return nil }
        return Image(nsImage: ns)
    }
    #endif

    private static func byteLabel(_ bytes: Int) -> String {
        if bytes < 1024 { return "\(bytes) B" }
        if bytes < 1024 * 1024 { return String(format: "%.1f KB", Double(bytes) / 1024) }
        return String(format: "%.1f MB", Double(bytes) / (1024 * 1024))
    }

    private func systemBubble(_ message: RoomMessage) -> some View {
        VStack(spacing: 2) {
            Text("System")
                .font(TypeScale.font(TypeScale.micro, weight: .semibold))
                .foregroundStyle(Tokens.textTertiary)
            Text(message.text)
                .font(TypeScale.font(TypeScale.caption))
                .foregroundStyle(Tokens.textSecondary)
                .textSelection(.enabled)
                .multilineTextAlignment(.center)
                .fixedSize(horizontal: false, vertical: true)
            if let at = message.at {
                Text(at.formatted(date: .omitted, time: .shortened))
                    .font(.system(size: 10, design: .monospaced))
                    .foregroundStyle(Tokens.textTertiary)
            }
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 7)
        .background(RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
            .fill(Tokens.surface))
        .frame(maxWidth: .infinity)
        .contextMenu {
            MessageMenuRow.action("Copy Message", symbol: "doc.on.doc") {
                copy(message.text)
            }
        }
    }

    private func insertReply(to message: RoomMessage) {
        let prefix = "@\(message.speaker) "
        // Reply is an address hint, not a routing promise, and never overwrites existing draft text.
        if !session.draft.hasPrefix(prefix) {
            session.draft = prefix + session.draft
        }
    }

    private func editInComposer(_ message: RoomMessage) {
        guard message.isOwner else { return }
        if session.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            session.draft = message.text
        } else {
            failure = "Clear the composer first to edit an older message, or use Copy Message."
        }
    }

    /// Your own words: the accent bubble a conversation puts around what you sent.
    ///
    /// Unchanged on purpose. This is the one bubble whose colour is the *app's*, not a bot's, and the
    /// brief was explicit that it keeps today's look while the bot's own messages take its colour.
    private func messageBubble(_ text: String) -> some View {
        Text(text)
            .font(TypeScale.font(TypeScale.chatBody))
            .foregroundStyle(Tokens.accentText)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
            .lineSpacing(TypeScale.chatLineSpacing)
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
                    .fill(Tokens.accentSoft)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
                    .strokeBorder(Tokens.borderStrong, lineWidth: 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous))
    }

    /// The colour a bot's own message in this room is drawn in — the same answer the speaker's face,
    /// the roster chip and its bubble all take, because it comes from the one resolver.
    private func botBubbleTint(for speaker: String) -> BotAvatarBubble {
        BotAvatarTint.resolve(botID: speaker,
                              face: icons[speaker],
                              avatars: avatarLibrary).bubble(lightPage: Tokens.isLightPage)
    }

    /// A bot's words, in that bot's colour: fill, border and ink all from `BotAvatarBubble`, whose
    /// ink is measured against its own fill rather than assumed. The content is the caller's (the
    /// room's markdown renderer, or the plain `Text` fallback) and the chrome is this one place.
    private func botBubble<Content: View>(_ content: Content, tint: BotAvatarBubble) -> some View {
        content
            .foregroundStyle(tint.ink)
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(
                RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
                    .fill(tint.fill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous)
                    .strokeBorder(tint.border, lineWidth: 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: Tokens.radiusGrouped, style: .continuous))
            // The frame last, so the bubble hugs what the bot said and the *row* takes the width —
            // the mirror of your own bubble, which hugs its words on the right.
            .frame(maxWidth: .infinity, alignment: .leading)
    }

    // MARK: Message actions

    /// Read a message out loud.
    ///
    /// On the phone this goes through the same voice the conversation uses — the host's TTS played
    /// through an `.playback` audio session — because a bare `AVSpeechSynthesizer` is silent under
    /// the ringer switch, which is exactly how this button looked broken. The Mac has no
    /// server-side voice, and a desktop has no silent switch, so it speaks locally.
    private func readAloud(_ message: RoomMessage) {
        if speakingSeq == message.seq {
            readTask?.cancel()
            readTask = nil
            speakingSeq = nil
            return
        }
        readTask?.cancel()
        speakingSeq = message.seq
        #if os(macOS) && canImport(AVFoundation)
        if speak == nil {
            Self.speaker.stopSpeaking(at: .immediate)
            Self.speaker.speak(AVSpeechUtterance(string: message.text))
            speakingSeq = nil
            return
        }
        #endif
        if let speak {
            let seq = message.seq
            let text = message.text
            readTask = Task {
                defer { if speakingSeq == seq { speakingSeq = nil } }
                do { try await speak(text) }
                catch {
                    if !Task.isCancelled { failure = error.localizedDescription }
                }
            }
        } else {
            speakingSeq = nil
        }
    }

    private func copy(_ text: String) {
        #if os(macOS)
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
        #else
        UIPasteboard.general.string = text
        #endif
    }

    /// One glyph of the row under a message: dim, small, and a button, not decoration.
    private func messageAction(_ systemName: String, label: String,
                               action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Image(systemName: systemName)
                .font(.system(size: 12, weight: .medium))
                .foregroundStyle(Tokens.textTertiary)
                .frame(width: 44, height: 44)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
        .duneFocusQuiet()
    }

    /// Reactions live on this device, keyed by room and log position: the host's room log has no
    /// reaction verb, so writing one into the transcript would invent an event that never happened.
    private func reactionKey(for message: RoomMessage) -> String {
        "\(storageScope):\(room.id):\(message.seq)"
    }

    /// Decode the local reaction map once per room visit, not once per visible bubble.
    private func loadReactions() {
        guard let data = storedReactions.data(using: .utf8),
              let decoded = try? JSONDecoder().decode([String: String].self, from: data) else {
            reactionMap = [:]
            return
        }
        reactionMap = decoded
    }

    private func setReaction(_ emoji: String, for message: RoomMessage) {
        var values = reactionMap
        let key = reactionKey(for: message)
        values[key] = values[key] == emoji ? nil : emoji
        reactionMap = values
        if let data = try? JSONEncoder().encode(values), let encoded = String(data: data, encoding: .utf8) {
            storedReactions = encoded
        }
    }

    /// One popover per row, driven by which row's glyph was tapped.
    private func reactingBinding(for message: RoomMessage) -> Binding<Bool> {
        Binding(get: { reactingSeq == message.seq },
                set: { open in
                    if open { reactingSeq = message.seq }
                    else if reactingSeq == message.seq { reactingSeq = nil }
                })
    }

    private func reactionPicker(for message: RoomMessage) -> some View {
        LazyVGrid(columns: Array(repeating: GridItem(.fixed(44), spacing: 4), count: 3), spacing: 4) {
            ForEach(Self.reactionEmoji, id: \.self) { emoji in
                Button {
                    setReaction(emoji, for: message)
                    reactingSeq = nil
                } label: {
                    Text(emoji)
                        .font(.system(size: 26))
                        .frame(width: 44, height: 44)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("React with \(emoji)")
                .accessibilityHint("Select again to remove this reaction")
                .duneFocusQuiet()
            }
        }
        .padding(8)
        .frame(width: 156)
    }

    /// Typing `@` offers the room's bots as an address hint. The direct host currently fans a room
    /// message out to every member regardless of mentions, so the UI never promises targeting.
    ///
    /// The field itself is the design system's `Composer` — the same control a bot's chat uses — so
    /// the two conversations in this app feel like one app: same card, same Return. There is no hint
    /// line and nothing in the placeholder that teaches: a room used to carry a keyboard reference —
    /// send, shift-return for a new line, @ to pick a bot — under the field, removed at the owner's
    /// request (2026-11-25) as a line a person reads once and pays for forever.
    private var pendingFiles: [RoomAttachment] { session.pendingFiles }

    private var composer: some View {
        VStack(spacing: 0) {
            if !pendingFiles.isEmpty { pendingBar }
            if let query = mentionQuery {
                suggestionList(query)
                Hairline(color: Tokens.border)
            }
            if !session.outbox.isEmpty { outboxSection }
            if !session.activeSends.isEmpty { activeSendsSection }
            if let note = session.uploadingNote {
                Text(note)
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.horizontal, Geometry.chatGutter)
                    .padding(.top, 4)
            }
            if !room.supportsAttachments && !session.readOnly {
                Text("Files aren't supported in group chats on this host yet.")
                    .font(TypeScale.font(TypeScale.caption))
                    .foregroundStyle(Tokens.textTertiary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, Geometry.chatGutter)
                    .padding(.top, 4)
            }
            if let failureText = failure ?? session.failure {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .font(.system(size: 10))
                        .foregroundStyle(Tokens.warning)
                    Text(failureText)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(3)
                    Spacer(minLength: 4)
                    Button("Retry now") {
                        failure = nil
                        session.clearFailure()
                        Task { await session.refresh() }
                    }
                    .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                    .buttonStyle(.plain)
                    .foregroundStyle(Tokens.accentText)
                    .duneFocusQuiet()
                    Button("Dismiss") {
                        failure = nil
                        session.clearFailure()
                    }
                    .font(TypeScale.font(TypeScale.caption))
                    .buttonStyle(.plain)
                    .foregroundStyle(Tokens.textTertiary)
                    .duneFocusQuiet()
                }
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.bottom, 4)
            }
            Composer(text: $session.draft,
                     placeholder: "Message the group",
                     isSending: session.sending,
                     isDisabled: session.sending || session.readOnly,
                     hasAttachments: !pendingFiles.isEmpty,
                     showsAttach: room.supportsAttachments && !session.readOnly,
                     onSend: { Task { await postWithGuards() } },
                     onAttach: {
                         guard room.supportsAttachments, !session.readOnly else {
                             failure = RoomFailure.unsupportedAttachments.localizedDescription
                             return
                         }
                         #if os(iOS)
                         withAnimation(.spring(response: 0.26, dampingFraction: 0.86)) {
                             showingAttachOptions.toggle()
                         }
                         #else
                         showingImporter = true
                         #endif
                     },
                     onAttachItems: { items in
                         guard room.supportsAttachments, !session.readOnly else {
                             failure = RoomFailure.unsupportedAttachments.localizedDescription
                             return
                         }
                         let incoming = items.map {
                             RoomAttachment(name: $0.name, data: $0.data, isImage: $0.isImage)
                         }
                         Task { await ingest(incoming) }
                     })
                // Anchored to the composer's '+' control, exactly like the bot chat card:
                // an in-place overlay above the button, not a system sheet or centered dialog.
                .overlay(alignment: .topLeading) {
                    #if os(iOS)
                    if showingAttachOptions {
                        RoomAttachmentMenu { choice in
                            showingAttachOptions = false
                            switch choice {
                            case .photos: showingPhotos = true
                            case .files: showingImporter = true
                            }
                        }
                        .padding(.leading, 4)
                        .offset(y: -(RoomAttachmentMenu.height + 10))
                        .transition(.scale(scale: 0.9, anchor: .bottomLeading)
                            .combined(with: .opacity))
                    }
                    #endif
                }
                .onChange(of: session.draft) { _, text in
                    mentionQuery = Self.trailingMention(text)
                    #if os(iOS)
                    if showingAttachOptions {
                        withAnimation(.easeOut(duration: 0.16)) { showingAttachOptions = false }
                    }
                    #endif
                }
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.top, 8)
                .padding(.bottom, 8)
        }
        .background(Tokens.canvas)
        .background(
            Group {
                #if os(iOS)
                ComposerGestureRegion().allowsHitTesting(false)
                #else
                Color.clear
                #endif
            }
        )
    }

    /// Failed / unconfirmed submissions stay visible with explicit actions; nothing is auto-resent
    /// and recovering a draft never overwrites text typed meanwhile.
    /// Accepted sends: the upload/submission finished, but bot answers may still be running.
    /// Follows host member states; never pretends an accepted message failed because one bot did.
    private var activeSendsSection: some View {
        VStack(spacing: 4) {
            ForEach(session.activeSends) { send in
                HStack(alignment: .top, spacing: 6) {
                    Image(systemName: send.isTerminal ? "checkmark.circle" : "clock")
                        .font(.system(size: 11))
                    VStack(alignment: .leading, spacing: 2) {
                        Text(Self.activeSendLabel(send))
                            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                        if !send.members.isEmpty {
                            Text(send.members.map { "\($0.bot): \($0.status)" }.joined(separator: " · "))
                                .font(TypeScale.font(TypeScale.micro))
                                .foregroundStyle(Tokens.textTertiary)
                                .lineLimit(2)
                        }
                    }
                    Spacer(minLength: 0)
                    if !send.isTerminal {
                        Button("Check") { Task { await session.pollActiveSend(send.eventID) } }
                            .font(TypeScale.font(TypeScale.caption))
                            .duneFocusQuiet()
                    }
                }
                .foregroundStyle(Tokens.textSecondary)
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(RoundedRectangle(cornerRadius: 8).fill(Tokens.surface))
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, 4)
    }

    private static func activeSendLabel(_ send: RoomActiveSend) -> String {
        switch send.status {
        case "accepted": return "Accepted — bots starting…"
        case "responding":
            let working = send.members.filter { $0.status == "responsive" || $0.status == "responding" || $0.status == "pending" }.count
            return working > 0 ? "Bots working — \(working) still answering…" : "Bots working…"
        case "completed": return "Sent — all bots answered"
        case "partial": return "Sent — some bots did not answer"
        case "failed": return "Sent — bot replies failed"
        case "interrupted": return "Host restarted — replies interrupted"
        default: return "Status unavailable — Check status"
        }
    }

    private var outboxSection: some View {
        VStack(spacing: 6) {
            ForEach(session.outbox) { item in
                VStack(alignment: .leading, spacing: 4) {
                    HStack(spacing: 6) {
                        Image(systemName: item.status == .ambiguous ? "questionmark.circle.fill"
                              : item.status == .rejected ? "exclamationmark.triangle.fill"
                              : "arrow.up.circle")
                            .font(.system(size: 11))
                            .foregroundStyle(item.status == .ambiguous ? Tokens.warning : Tokens.danger)
                        Text(item.status == .ambiguous ? "Delivery unconfirmed"
                             : item.status == .rejected ? "Not sent"
                             : "Sending")
                            .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                            .foregroundStyle(Tokens.textSecondary)
                        Spacer(minLength: 4)
                    }
                    Text(item.text.isEmpty ? item.attachmentNames.joined(separator: ", ") : item.text)
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textMuted)
                        .lineLimit(2)
                    if let detail = item.detail {
                        Text(detail)
                            .font(TypeScale.font(TypeScale.micro))
                            .foregroundStyle(Tokens.textTertiary)
                            .lineLimit(2)
                    }
                    HStack(spacing: 12) {
                        if item.status == .rejected {
                            Button("Retry") { Task { await session.retryRejected(item.id) } }
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .duneFocusQuiet()
                        } else if item.status == .ambiguous {
                            Button("Check status") { Task { await session.reconcile(item.id) } }
                                .font(TypeScale.font(TypeScale.caption, weight: .semibold))
                                .duneFocusQuiet()
                        }
                        if item.status != .sending {
                            Button("Recover draft") { session.recoverDraft(item.id) }
                                .font(TypeScale.font(TypeScale.caption))
                                .duneFocusQuiet()
                            Button("Delete", role: .destructive) { session.deleteOutbox(item.id) }
                                .font(TypeScale.font(TypeScale.caption))
                                .duneFocusQuiet()
                        }
                        Spacer(minLength: 0)
                    }
                    .buttonStyle(.plain)
                    .foregroundStyle(Tokens.accentText)
                }
                .padding(8)
                .background(RoundedRectangle(cornerRadius: 8).fill(Tokens.surface))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(Tokens.border, lineWidth: 1))
            }
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, 6)
    }

    @MainActor
    private func postWithGuards() async {
        guard !session.readOnly else {
            failure = "This group was disbanded; history is read-only."
            return
        }
        guard !session.sending else { return }
        if pendingFiles.count > Self.maxAttachmentFiles {
            failure = "At most 4 files can go in one group message."
            return
        }
        if !pendingFiles.isEmpty {
            guard room.supportsAttachments else {
                failure = RoomFailure.unsupportedAttachments.localizedDescription
                return
            }
            guard pendingFiles.count <= 4 else {
                failure = "At most 4 files can go in one group message."
                return
            }
        }
        await session.post()
    }

    /// The files waiting to go with the next message.
    private var pendingBar: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(Array(pendingFiles.enumerated()), id: \.offset) { index, file in
                    HStack(spacing: 5) {
                        Image(systemName: file.isImage ? "photo" : "doc")
                            .font(.system(size: 10))
                        Text(file.name)
                            .font(TypeScale.font(TypeScale.caption))
                            .lineLimit(1)
                        Button {
                            session.removePendingFile(at: index)
                        } label: {
                            Image(systemName: "xmark")
                                .font(.system(size: 8, weight: .bold))
                                .frame(minWidth: 28, minHeight: 28)
                        }
                        .buttonStyle(.plain)
                        .duneFocusQuiet()
                    }
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.horizontal, 8)
                    .padding(.vertical, 4)
                    .background(Tokens.surface)
                    .clipShape(Capsule())
                }
            }
            .padding(.horizontal, Geometry.chatGutter)
            .padding(.vertical, 6)
        }
    }

    /// Prepare and add picked/pasted/shared files through the one shared image pipeline. Every
    /// path (Photos, Files, paste) lands here, so HEIC is normalized to real JPEG and mislabeled
    /// bytes never reach Send as a fake `.jpg`. Budget failures name the file instead of dropping it.
    private func ingest(_ incoming: [RoomAttachment]) async {
        for raw in incoming {
            guard !Task.isCancelled else { return }
            do {
                let prepared = try await Self.prepareAttachment(raw)
                let existing = pendingFiles.reduce(0) { $0 + $1.data.count }
                guard pendingFiles.count < Self.maxAttachmentFiles else {
                    failure = "At most 4 files can go in one group message."
                    continue
                }
                guard existing + prepared.data.count <= Self.maxAttachmentBytes else {
                    failure = "\(raw.name) would push the group attachments past 24 MB."
                    continue
                }
                session.addPendingFile(prepared)
            } catch {
                failure = "\(raw.name): \(error.localizedDescription)"
            }
        }
    }

    private func loadFiles(_ urls: [URL]) async {
        for url in urls {
            guard !Task.isCancelled else { return }
            do {
                let attachment = try await Self.readAttachment(url)
                await ingest([attachment])
            } catch {
                failure = "\(url.lastPathComponent): \(error.localizedDescription)"
            }
        }
    }

    private static func prepareAttachment(_ file: RoomAttachment) async throws -> RoomAttachment {
        try await Task.detached(priority: .userInitiated) {
            let prepared = try AttachmentImagePreparation.prepare(
                data: file.data, name: file.name, isImage: file.isImage,
                limit: 8 * 1024 * 1024)
            return RoomAttachment(id: file.id, name: prepared.name,
                                  data: prepared.data, isImage: prepared.isImage)
        }.value
    }

    private static func readAttachment(_ url: URL) async throws -> RoomAttachment {
        try await Task.detached(priority: .userInitiated) {
            let scoped = url.startAccessingSecurityScopedResource()
            defer { if scoped { url.stopAccessingSecurityScopedResource() } }
            let values = try url.resourceValues(forKeys: [.fileSizeKey, .isRegularFileKey])
            if let isRegular = values.isRegularFile, !isRegular {
                throw RoomAttachmentError.notAFile
            }
            let type = UTType(filenameExtension: url.pathExtension)
            let isImage = type?.conforms(to: .image) ?? false
            let prepared = try AttachmentImagePreparation.prepare(
                url: url, name: url.lastPathComponent, isImage: isImage,
                limit: 8 * 1024 * 1024)
            return RoomAttachment(name: prepared.name, data: prepared.data, isImage: prepared.isImage)
        }.value
    }

    private func suggestionList(_ query: String) -> some View {
        let matches = room.members.filter {
            query.isEmpty || $0.mention.lowercased().hasPrefix(query.lowercased())
        }
        return ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 8) {
                ForEach(matches) { member in
                    Button { insert(member.mention) } label: {
                        Text("@\(member.mention)")
                            .font(TypeScale.font(TypeScale.caption, weight: .medium))
                            .padding(.horizontal, 9)
                            .padding(.vertical, 5)
                            .background(Tokens.surface)
                            .clipShape(Capsule())
                            .frame(minHeight: 36)
                    }
                    .buttonStyle(.plain)
                    .duneFocusQuiet()
                }
                if matches.isEmpty {
                    Text("no bot in this room matches")
                        .font(TypeScale.font(TypeScale.caption))
                        .foregroundStyle(Tokens.textTertiary)
                }
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 4)
        }
    }

    /// The `@word` being typed at the end of the draft, only after a real mention boundary (not an
    /// email address or mid-word `@`).
    private static func trailingMention(_ text: String) -> String? {
        guard let at = mentionAt(in: text) else { return nil }
        let tail = text[text.index(after: at)...]
        guard !tail.contains(" "), !tail.contains("\n"), !tail.contains("\t") else { return nil }
        return String(tail)
    }

    private static func mentionAt(in text: String) -> String.Index? {
        guard let at = text.lastIndex(of: "@") else { return nil }
        if at != text.startIndex {
            let previous = text[text.index(before: at)]
            guard previous == " " || previous == "\n" || previous == "\t" else { return nil }
        }
        return at
    }

    private func insert(_ handle: String) {
        guard let at = Self.mentionAt(in: session.draft) else { return }
        session.draft = String(session.draft[..<at]) + "@\(handle) "
        mentionQuery = nil
    }
}

#if os(iOS)
/// Keep the modifier on the actual vertical ScrollView, not its parent or the horizontal
/// roster. The real controls set the effect's geometry and the safe area exactly once.
private struct RoomNativeScrollEdge<Header: View>: ViewModifier {
    let enabled: Bool
    let header: Header

    @ViewBuilder
    func body(content: Content) -> some View {
        if #available(iOS 26.0, *), enabled {
            content
                .safeAreaBar(edge: .top, spacing: 0) { header }
                .scrollEdgeEffectStyle(.soft, for: .top)
                .scrollEdgeEffectHidden(false, for: .top)
        } else {
            content
        }
    }
}
#endif

private struct RoomBottomPreferenceKey: PreferenceKey {
    static var defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = nextValue()
    }
}

private enum RoomAttachmentError: LocalizedError {
    case tooLarge
    case notAFile

    var errorDescription: String? {
        switch self {
        case .tooLarge: return "The file is larger than the 8 MB group attachment limit."
        case .notAFile: return "That item is not a regular file."
        }
    }
}

// MARK: - Row

/// One group chat in a list: its name, the bots in it as overlapping faces, who spoke last, and when.
///
/// The faces are not decoration — a room's membership is frozen at creation, so the row is the only
/// place that answers "who is in this one?" without opening it.
public struct GroupChatRow: View {
    private let room: RoomSummary
    private let icons: [String: BotFaceChoice]
    /// How many bot messages are waiting in this room, drawn on its faces the way a bot's count
    /// sits on its portrait. Zero draws nothing.
    private let unread: Int

    public init(room: RoomSummary, icons: [String: BotFaceChoice], unread: Int = 0) {
        self.room = room
        self.icons = icons
        self.unread = unread
    }

    public var body: some View {
        HStack(alignment: .center, spacing: Geometry.rosterRowGap) {
            // The room's faces read at the same weight as a bot's single portrait, so a group chat
            // and a bot sit in the list as equals. Unread is the same 8 pt dot a bot row uses —
            // the count lives in the app badge, not in the row.
            faces
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(room.name)
                        .font(TypeScale.font(Tokens.rosterName, weight: unread > 0 ? .semibold : .medium))
                        .foregroundStyle(Tokens.textPrimary)
                        .lineLimit(1)
                    Spacer(minLength: 6)
                    if let at = room.lastAt ?? room.updatedAt {
                        Text(RelativeTime.stamp(at))
                            .font(TypeScale.font(Tokens.rosterMeta))
                            .foregroundStyle(Tokens.textTertiary)
                            .monospacedDigit()
                            .fixedSize()
                    }
                    if unread > 0 {
                        Circle()
                            .fill(Tokens.accent)
                            .frame(width: 8, height: 8)
                            .accessibilityLabel("unread")
                    }
                }
                HStack(spacing: 4) {
                    if room.lastFromOwner || room.lastSpeaker != nil {
                        Text(room.lastFromOwner ? "You" : "@\(room.lastSpeaker ?? "")")
                            .font(TypeScale.font(Tokens.rosterMeta, weight: .semibold))
                            .foregroundStyle(Tokens.textMuted)
                        MarkdownPreviewText(raw: room.lastText, plain: speakerLine, limit: 140)
                            .font(TypeScale.font(Tokens.rosterMeta))
                            .foregroundStyle(Tokens.textTertiary)
                            .lineLimit(1)
                    } else if let text = room.lastText, !text.isEmpty {
                        // A system line or a legacy row with no speaker label still previews its text.
                        MarkdownPreviewText(raw: text, plain: speakerLine, limit: 140)
                            .font(TypeScale.font(Tokens.rosterMeta))
                            .foregroundStyle(Tokens.textTertiary)
                            .lineLimit(1)
                    } else {
                        Text(room.members.map { "@\($0.mention)" }.joined(separator: " "))
                            .font(TypeScale.font(Tokens.rosterMeta))
                            .foregroundStyle(Tokens.textTertiary)
                            .lineLimit(1)
                    }
                }
                .truncationMode(.tail)
            }
        }
        .contentShape(Rectangle())
    }

    /// `You: sounds good` — the speaker is already a label, so the preview is only the words.
    private var speakerLine: String {
        let text = (room.lastText ?? "").replacingOccurrences(of: "\n", with: " ")
        return text.isEmpty ? "no messages yet" : text
    }

    /// Up to three faces, each tucked under the one before it, sized so the stack reads as one
    /// portrait beside a 38 pt bot face. The plate behind each face is `StackedBotFaces`' question:
    /// a drawn avatar carries its own outline and gets none.
    private var faces: some View {
        HStack(spacing: -8) {
            StackedBotFaces(faces: room.members.prefix(3).map {
                                StackedBotFaces.Face(id: $0.profile, color: icons[$0.profile]?.raw)
                            },
                            size: 30,
                            spacing: -8)
            if room.members.count > 3 {
                Text("+\(room.members.count - 3)")
                    .font(TypeScale.font(TypeScale.micro, weight: .semibold))
                    .foregroundStyle(Tokens.textMuted)
                    .padding(.leading, 10)
            }
        }
        .fixedSize()
    }
}


#if os(iOS)
/// Two-choice attach card for a group room, anchored above the composer's + button in the same
/// place and style as the bot chat's `AttachmentMenu`. No system dialog: the button itself is the
/// anchor and the card disappears before a picker is presented.
private enum RoomAttachmentChoice { case photos, files }

private struct RoomAttachmentMenu: View {
    let onPick: (RoomAttachmentChoice) -> Void

    static let rowHeight: CGFloat = 56
    static let width: CGFloat = 252
    static let corner: CGFloat = 24
    static var height: CGFloat { rowHeight * 2 + 20 }

    var body: some View {
        VStack(spacing: 0) {
            row("Photo Library", systemImage: "photo") { onPick(.photos) }
            row("File…", systemImage: "folder") { onPick(.files) }
        }
        .padding(.vertical, 10)
        .frame(width: Self.width)
        .duneGlass(RoundedRectangle(cornerRadius: Self.corner, style: .continuous))
        .shadow(color: .black.opacity(0.30), radius: 22, y: 10)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Add attachment")
    }

    private func row(_ title: String, systemImage: String, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 14) {
                Image(systemName: systemImage)
                    .font(.system(size: 18, weight: .regular))
                    .frame(width: 24)
                    .foregroundStyle(Tokens.textPrimary)
                Text(title)
                    .font(.system(size: 17, weight: .regular))
                    .foregroundStyle(Tokens.textPrimary)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 18)
            .frame(height: Self.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .duneFocusQuiet()
    }
}
#endif
