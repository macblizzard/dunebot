import DuneKit
import SwiftUI
import DuneAppKit
import DuneUI

/// A bot's own page, sliding up from the bottom, opened by tapping the pill.
///
/// It used to be a panel that slid in from the trailing edge, which meant the chat stayed half
/// visible behind a strip of verbs. The page a phone actually wants is the bot's: its portrait and
/// name at the top with one way to *edit* it, then the verbs in groups you can read at a glance —
/// the shape the reference apps use, where the header answers "which bot" and the list answers
/// "what can I do to it".
///
/// Closed by the back button in the corner or by swiping down. A full-height page, not a card:
/// this belongs to the chat it came from and it covers it whole.
struct ConversationDrawer: View {
    let title: String
    let subtitle: String?
    /// The stored `#RRGGBB::shape_N`, or nil for the face the bot's id derives.
    let face: BotFaceChoice?
    /// Whose page this is, so the face is the one the roster shows.
    let botID: String
    /// What that bot is doing.
    let activity: BotAvatarActivity
    let isCompressing: Bool
    let hasAnyUnread: Bool
    let canSpeak: Bool
    let speakReplies: Bool

    let onComputer: () -> Void
    let onWorkspace: () -> Void
    /// The model, the effort level and the aux/vision model: the desktop's Model row, ported.
    let onModel: () -> Void
    let onSkills: () -> Void
    let onMCP: () -> Void
    let onRoutines: () -> Void
    let onNotes: () -> Void
    let onSoul: () -> Void
    let onMemory: () -> Void
    let onSearch: () -> Void
    let onSettings: () -> Void
    let onCompact: () -> Void
    let onMarkAllRead: () -> Void
    let onSpeakChange: (Bool) -> Void
    let onReset: () -> Void
    /// Whether the host can retire and re-mint this bot's conversation (`HostRoute.sessionCreate`).
    /// Defaulted true so a preview or a fixture draws the page it always drew.
    var canReset: Bool = true

    /// The conversation's own name, as the host last said it (the roster row carries `title`).
    var conversationTitle: String? = nil
    /// Whether the host serves a rename and an archive (`HostRoute.sessionTitle` / `.sessionArchive`).
    var canTitle: Bool = true
    var canArchive: Bool = true
    /// What a reset or an archive has kept, for the row that opens the archive.
    var archivedCount: Int = 0

    /// The three verbs the daemon serves on the conversation itself: rename, archive, and the
    /// archive it keeps. They were the engine's session menu; they are the bot's own page now.
    let onRename: () -> Void
    let onArchive: () -> Void
    let onArchivedList: () -> Void
    var onShareChat: () -> Void = {}

    let onClose: () -> Void

    /// The drawer's content outgrew one screen when the Model row arrived, so its ScrollView now owns
    /// the pan gesture. A plain `.gesture` on the page stopped firing; the dismiss drag has to live
    /// alongside the scroll and only close from the top of the content.
    @State private var scrollOffset: CGFloat = 0
    @Environment(\.dynamicTypeSize) private var dynamicTypeSize

    var body: some View {
        VStack(spacing: 0) {
            topBar

            ScrollView {
                VStack(spacing: 20) {
                    header
                    verbs
                    footer
                }
                .padding(.horizontal, Geometry.chatGutter)
                .padding(.top, 6)
                .padding(.bottom, 40)
                .background(GeometryReader { geometry in
                    Color.clear.preference(
                        key: DrawerScrollOffsetKey.self,
                        value: geometry.frame(in: .named("dunebot-drawer-scroll")).minY)
                })
            }
            .coordinateSpace(name: "dunebot-drawer-scroll")
            .onPreferenceChange(DrawerScrollOffsetKey.self) { scrollOffset = $0 }
            .scrollBounceBehavior(.basedOnSize)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .background(Tokens.canvas)
        .transition(.move(edge: .bottom))
        .accessibilityAddTraits(.isModal)
        .simultaneousGesture(
            // Swipe down from the top of the drawer to put it away. `simultaneous` matters: the
            // drawer scrolls now, and a regular `.gesture` loses to the ScrollView's pan entirely.
            // The offset guard keeps a downward drag in the middle of the list as a scroll, not a
            // dismissal — only a finger at the top of the content closes the page.
            DragGesture(minimumDistance: 24)
                .onEnded { value in
                    guard scrollOffset >= -2,
                          value.translation.height > 80,
                          abs(value.translation.height) > abs(value.translation.width) else { return }
                    onClose()
                }
        )
    }

    /// The one control that is always in the same place: back.
    private var topBar: some View {
        HStack {
            Button {
                Haptics.selection()
                onClose()
            } label: {
                Image(systemName: "chevron.left")
                    .font(.system(size: 15, weight: .semibold))
                    .foregroundStyle(Tokens.textPrimary)
                    .frame(width: 44, height: 44)
                    .duneGlass(Circle(), interactive: true)
                    .contentShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close the bot page")
            .duneFocusQuiet()

            Spacer(minLength: 0)
        }
        .padding(.horizontal, Geometry.chatGutter)
        .padding(.top, 4)
    }

    /// The bot, at a size that says which page you are on, with the one verb that is about the bot
    /// itself rather than its contents.
    private var header: some View {
        VStack(spacing: 12) {
            BotAvatarView(identity: botID, color: face?.raw, activity: activity, size: 72,
                          animates: activity != .idle)

            Text(title)
                .font(TypeScale.font(TypeScale.sessionTitle, weight: .semibold))
                .foregroundStyle(Tokens.textPrimary)
                .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                .fixedSize(horizontal: false, vertical: dynamicTypeSize.isAccessibilitySize)
                .multilineTextAlignment(.center)

            Button {
                Haptics.selection()
                onSettings()
            } label: {
                Text("Edit")
                    .font(TypeScale.font(TypeScale.sm, weight: .medium))
                    .foregroundStyle(Tokens.textPrimary)
                    .padding(.horizontal, 18)
                    .frame(height: Geometry.touchTarget)
                    .duneGlass(Capsule(), interactive: true)
                    .contentShape(Capsule())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Edit \(title)")
            .duneFocusQuiet()
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 4)
    }

    /// Everything you can do to this bot, in groups. A panel per group and a rule between rows: a
    /// rule that runs edge to edge stops reading as a separator and starts reading as a stripe,
    /// which is what the old list had.
    private var verbs: some View {
        VStack(spacing: 14) {
            panel {
                row("Computer", systemImage: "display", run: onComputer)
                rowDivider
                // "Library", not "Workspace": the row opens this bot's files, and the word the
                // desktop uses for the *agent's* own working folder is a developer's word for it.
                // The row's own screen keeps saying where the files are.
                row("Library", systemImage: "folder", run: onWorkspace)
                rowDivider
                // Where the model, effort and aux/vision model live now: they used to be buried in the
                // Edit sheet, which is about who the bot *is* (asked for 2026-11-17).
                row("Model", systemImage: "cpu", hint: "Choose the model and effort for this bot", run: onModel)
                rowDivider
                // Find is a common destination, so it sits with the other first-page verbs instead of
                // below the persona documents.
                row("Search conversations", systemImage: "magnifyingglass",
                    hint: "Find messages in the loaded conversation", run: onSearch)
            }

            panel {
                row("Skills", systemImage: "book.closed", hint: "Folders the bot can load", run: onSkills)
                rowDivider
                // "MCP", not "MCP servers": the acronym already says what it is, and the row is a
                // door, not a sentence.
                row("MCP", systemImage: "puzzlepiece.extension", hint: "Tool servers for this bot", run: onMCP)
                rowDivider
                // What the bot does without being asked. Its own row, above the search, because a
                // schedule is host state and the two rows it sits between are about this device.
                row("Routines", systemImage: "clock.arrow.circlepath", hint: "Scheduled turns", run: onRoutines)
            }

            // What this bot *is*, as against what it can reach for: the prompt file it is built on,
            // and what it carries into every turn. Both used to need a long press on the list, which
            // is a gesture nobody discovers (reported 2026-11-14).
            // The owner's own plan for this bot: the same note the Mac opens, from the same file on
            // the host, so a list written at the desk is on the phone (asked for 2026-11-14).
            panel {
                row("Notes", systemImage: "note.text", run: onNotes)
            }

            panel {
                row("Soul", systemImage: "doc.text", hint: "Persona and soul document", run: onSoul)
                rowDivider
                row("Memory", systemImage: "brain", hint: "What this bot remembers", run: onMemory)
            }

            // Settings is gone from this page: Edit, in the header, opens the same sheet, and two
            // doors to one room is one door too many.

            // Compaction, the unread sweep and spoken replies are gone from this page: the first
            // two happen on their own (the host compacts at its own threshold; its sweep keeps the
            // badges), and the third belongs beside the microphone that records, not in a list of
            // things a page can do.

            // The conversation's own verbs, in the order they act: name it, put it away, read what
            // was put away. `PATCH`/`POST …/conversation`, so they are drawn for a bot the host
            // serves rather than gated on an engine.
            panel {
                row("Share chat", systemImage: "square.and.arrow.up", run: onShareChat)
                rowDivider
                if canTitle {
                    row(conversationTitle.map { "Name: \($0)" } ?? "Name this conversation",
                        systemImage: "pencil", run: onRename)
                    rowDivider
                }
                if canArchive {
                    row("Archive conversation", systemImage: "archivebox", run: onArchive)
                    rowDivider
                }
                row(archivedCount > 0
                    ? "Previous conversations · \(archivedCount)"
                    : "Previous conversations",
                    systemImage: "clock.arrow.circlepath", run: onArchivedList)
            }

            if canReset {
                panel {
                    row("Reset chat", systemImage: "arrow.counterclockwise",
                        tone: Tokens.danger, run: onReset)
                }
            }
        }
    }

    // The swipe hint is gone: the back button is in the corner, and a page that has to tell you
    // how to leave it is a page that has not finished being a page.
    @ViewBuilder
    private var footer: some View { EmptyView() }

    /// One group of verbs: the sheet's colour, generous corners, nothing outside it.
    private func panel<Content: View>(@ViewBuilder _ content: () -> Content) -> some View {
        VStack(spacing: 0) { content() }
            .background(Tokens.sheet,
                        in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    }

    private var rowDivider: some View {
        Rectangle()
            .fill(Tokens.border)
            .frame(height: 1)
            .padding(.leading, 48)
    }

    private func row(_ label: String, systemImage: String, isDisabled: Bool = false,
                     isBusy: Bool = false, tone: Color? = nil, hint: String? = nil,
                     run: @escaping () -> Void) -> some View {
        Button {
            Haptics.selection()
            run()
        } label: {
            HStack(spacing: 12) {
                Image(systemName: systemImage)
                    .font(.system(size: 15))
                    .foregroundStyle(tone ?? Tokens.textSecondary)
                    .frame(width: 22)
                Text(label)
                    .font(TypeScale.font(TypeScale.md))
                    .foregroundStyle(tone ?? Tokens.textPrimary)
                    .lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)
                    .fixedSize(horizontal: false, vertical: dynamicTypeSize.isAccessibilitySize)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 8)
                if isBusy {
                    ProgressView().controlSize(.mini)
                } else {
                    Image(systemName: "chevron.right")
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(Tokens.textTertiary)
                }
            }
            .frame(maxWidth: .infinity, minHeight: Geometry.touchTarget, alignment: .leading)
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(isDisabled || isBusy)
        .opacity(isDisabled ? 0.45 : 1)
        .accessibilityHint(hint ?? "")
        .duneFocusQuiet()
        .duneQuietFocusRing(radius: Tokens.radiusControl)
    }
}

#if DEBUG
extension ConversationDrawer {
    /// Preview-only fixture: `PreviewFixture` has no host, so every closure is a no-op.
    static func preview() -> ConversationDrawer {
        ConversationDrawer(title: "assistant", subtitle: "team lead",
                           face: nil,
                           botID: "assistant",
                           activity: .idle,
                           isCompressing: false,
                           hasAnyUnread: true, canSpeak: true, speakReplies: false,
                           onComputer: {}, onWorkspace: {}, onModel: {}, onSkills: {}, onMCP: {},
                           onRoutines: {}, onNotes: {}, onSoul: {}, onMemory: {},
                           onSearch: {}, onSettings: {}, onCompact: {}, onMarkAllRead: {},
                           onSpeakChange: { _ in }, onReset: {},
                           onRename: {}, onArchive: {}, onArchivedList: {}, onClose: {})
    }
}
#endif

/// The drawer content's offset inside its own coordinate space. Zero at rest, negative once the
/// verbs have been scrolled up — the signal that a downward drag belongs to the list, not the door.
private enum DrawerScrollOffsetKey: PreferenceKey {
    static var defaultValue: CGFloat = 0

    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) {
        value = nextValue()
    }
}
