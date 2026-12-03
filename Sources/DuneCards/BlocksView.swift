import SwiftUI

/// A `blocks` card, drawn.
///
/// One implementation for both apps: the Mac and the phone reach it through `CardView`, exactly as
/// they reach every other card kind, so a chart cannot be a different chart on the phone. Colours
/// arrive through `CardTheme` — the same tokens the transcript uses — and nothing here invents one.
///
/// The document is `docs/BLOCKS.md`; `BlocksModel` decodes it and `BlocksBlockView` draws each type.
/// Two promises hold the whole surface up:
///
/// * **nothing is dropped and nothing is blank.** A type this build does not know draws its own name
///   and as much of its text as the document gave (`BlocksUnknownView`); a block with no content
///   left after decoding draws a quiet line rather than a gap.
/// * **a bot's string is text.** Every string is drawn with `Text(verbatim:)`: no markdown, no
///   attribute string, no interpolation into a format key. A bot that writes `<b>x</b>` has written
///   those five characters, and that is what the owner sees.
public struct BlocksCard: View {
    /// The widest a block card is ever drawn, in points.
    ///
    /// A card is a column of reading, not a panel that fills the window. The transcript around it is
    /// already capped at `Tokens.conversationMeasure` (960 pt), which is right for prose and too wide
    /// for a chart, a table or three numbers: past ~720 pt the lines get longer than an eye likes and
    /// a bigger window only adds empty space at the ends of them. So the card stops growing here and
    /// takes the width it is given when the window is narrower — the message on a phone is still
    /// edge to edge, because the screen is already narrower than this.
    ///
    /// The card is **not** centred in the extra width: it keeps the message's own left edge, so it
    /// stays visibly part of the bot's answer rather than floating in the middle of the column.
    /// Height is never fixed — it is whatever the content needs.
    public static let maximumWidth: CGFloat = 720

    private let card: Card
    private let theme: CardTheme
    private let onSend: ((String) -> Void)?

    /// - Parameters:
    ///   - card: a decoded card of kind `blocks`.
    ///   - theme: the app's palette, as every other card receives it.
    ///   - onSend: sends a message as the owner's next turn. `nil` on a read-only surface, where the
    ///     interactive blocks draw their content as text instead of as controls.
    public init(card: Card, theme: CardTheme = .dunebot, onSend: ((String) -> Void)? = nil) {
        self.card = card
        self.theme = theme
        self.onSend = onSend
    }

    private var blocks: [BlocksBlock] {
        card.blocks?.blocks ?? []
    }

    public var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if blocks.isEmpty {
                // A blocks card with nothing in it is still a card: one line, never an empty shape
                // the reader cannot tell from a failure to draw.
                Text(verbatim: "This answer has no blocks to draw.")
                    .font(.system(size: 12))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(blocks.enumerated()), id: \.offset) { _, block in
                    BlocksBlockView(block: block, theme: theme, onSend: onSend)
                }
            }
        }
        .padding(12)
        // The content column: capped, and still the message's left edge. A narrow window proposes
        // less than this and the card simply takes it (`maxWidth`, never a fixed `width`), so the
        // phone keeps its full-bleed card instead of acquiring a margin.
        .frame(maxWidth: Self.maximumWidth, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: theme.radiusCard, style: .continuous)
                .fill(theme.surface)
        )
        .overlay(
            RoundedRectangle(cornerRadius: theme.radiusCard, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
        // One element with children, like every other card: VoiceOver reads a card, not thirty
        // unrelated labels.
        .accessibilityElement(children: .contain)
    }
}

/// One block, drawn as its own type.
///
/// The switch is the guard's subject: every case in `docs/BLOCKS.md` has an arm here, and the last
/// arm is `.unknown`, which draws. A type added to the spec without an arm here would be a compiler
/// error, because `BlocksBlock` has one case per type.
struct BlocksBlockView: View {
    let block: BlocksBlock
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int = 0

    /// How deep containers may nest before they are drawn flat. A hostile document can nest a
    /// `section` in a `column` in a `grid` for as many levels as its 32 KB allows; past this the
    /// children are stacked instead, which loses no content and cannot recurse forever.
    static let maximumDepth = 4

    @ViewBuilder
    var body: some View {
        switch block {
        // Containers
        case .section(let section):
            BlocksSectionView(section: section, theme: theme, onSend: onSend, depth: depth)
        case .row(let children):
            BlocksRowView(children: children, theme: theme, onSend: onSend, depth: depth)
        case .grid(let children):
            BlocksGridView(children: children, theme: theme, onSend: onSend, depth: depth)
        case .columns(let children):
            BlocksColumnsView(children: children, theme: theme, onSend: onSend, depth: depth)
        case .tabs(let tabs):
            BlocksTabsView(tabs: tabs, theme: theme, onSend: onSend, depth: depth)
        case .include(let id):
            BlocksIncludeView(id: id, theme: theme)

        // Data
        case .chart(let chart):
            BlocksChartView(chart: chart, theme: theme)
        case .kpis(let items):
            BlocksKPIsView(items: items, theme: theme)
        case .table(let table):
            BlocksTableView(table: table, theme: theme)
        case .list(let list):
            BlocksListView(list: list, theme: theme, onSend: onSend)
        case .heatmap(let heatmap):
            BlocksHeatmapView(heatmap: heatmap, theme: theme)
        case .progress(let progress):
            BlocksProgressView(progress: progress, theme: theme)
        case .streak(let streak):
            BlocksStreakView(streak: streak, theme: theme)
        case .timeline(let timeline):
            BlocksTimelineView(timeline: timeline, theme: theme)
        case .flow(let flow):
            BlocksFlowView(flow: flow, theme: theme)
        case .steps(let steps):
            BlocksStepsView(steps: steps, theme: theme, onSend: onSend)
        case .layers(let layers):
            BlocksLayersView(layers: layers, theme: theme)
        case .flip(let flip):
            BlocksFlipView(flip: flip, theme: theme)
        case .checklist(let checklist):
            BlocksChecklistView(checklist: checklist, theme: theme, onSend: onSend)
        case .form(let form):
            BlocksFormView(form: form, theme: theme, onSend: onSend)
        case .calculator(let calculator):
            BlocksCalculatorView(calculator: calculator, theme: theme)
        case .simulate(let simulate):
            BlocksSimulateView(simulate: simulate, theme: theme)

        // Blocks that speak, and blocks that act
        case .callout(let callout):
            BlocksCalloutView(callout: callout, theme: theme)
        case .actions(let items):
            BlocksActionsView(items: items, theme: theme, onSend: onSend)
        case .tiles(let tiles):
            BlocksTilesView(tiles: tiles, theme: theme, onSend: onSend)
        case .images(let images):
            BlocksImagesView(images: images, theme: theme)
        case .source(let source):
            BlocksSourceView(source: source, theme: theme)
        case .file(let file):
            BlocksFileView(file: file, theme: theme)

        // Atoms
        case .heading(let text):
            BlocksHeadingView(text: text, theme: theme)
        case .text(let text):
            BlocksTextView(text: text, theme: theme)
        case .stat(let stat):
            BlocksStatView(stat: stat, theme: theme)
        case .divider:
            BlocksDividerView(theme: theme)
        case .badge(let badge):
            BlocksBadgeView(badge: badge, theme: theme)
        case .link(let link):
            BlocksLinkView(link: link, theme: theme)
        case .button(let button):
            BlocksButtonView(button: button, theme: theme, onSend: onSend)
        case .image(let image):
            BlocksImageView(image: image, theme: theme)
        case .bar(let bar):
            BlocksBarView(bar: bar, theme: theme)

        // A type this build does not know: drawn, never dropped.
        case .unknown(let type, let raw):
            BlocksUnknownView(type: type, raw: raw, summary: block.fallbackSummary, theme: theme)
        }
    }
}

// MARK: - The panel every block that needs a surface shares

/// A rounded panel: the shape a section, a callout, a table and a chart each draw their content on.
struct BlocksPanel<Content: View>: View {
    let theme: CardTheme
    let fill: Color?
    let radius: CGFloat?
    let content: () -> Content

    init(theme: CardTheme,
         fill: Color? = nil,
         radius: CGFloat? = nil,
         @ViewBuilder content: @escaping () -> Content) {
        self.theme = theme
        self.fill = fill
        self.radius = radius
        self.content = content
    }

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: radius ?? theme.radiusControl, style: .continuous)
    }

    var body: some View {
        content()
            .padding(11)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(shape.fill(fill ?? theme.canvas))
            .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
    }
}

// MARK: - Icons

/// The spec's icon names, resolved to SF Symbols.
///
/// One table, shared by every block that can carry an icon (a timeline stop, a flow node, a list row,
/// a tile). An unknown name is not a refusal and not a hole: it draws a dot, per the spec.
enum BlocksIcons {
    static let symbols: [String: String] = [
        "mail": "envelope",
        "rupee": "indianrupeesign.circle",
        "bell": "bell",
        "cal": "calendar",
        "check": "checkmark",
        "clock": "clock",
        "chart": "chart.bar",
        "photo": "photo",
        "spark": "sparkles",
        "chat": "bubble.left",
        "brain": "brain",
        "sun": "sun.max",
        "moon": "moon",
        "sunset": "sunset",
        "note": "note.text",
        "globe": "globe",
        "search": "magnifyingglass",
        "heart": "heart",
        "plane": "airplane",
        "bed": "bed.double",
        "food": "fork.knife",
        "walk": "figure.walk",
        "pin": "mappin",
        "trophy": "trophy",
        "lock": "lock",
        "star": "star",
        "leaf": "leaf",
        "flame": "flame",
        "ticket": "ticket",
        "info": "info.circle",
        "alert": "exclamationmark.triangle",
    ]

    /// What an unknown name draws: a dot.
    static let fallback = "circle.fill"

    static func symbol(for name: String?) -> String {
        guard let name, let symbol = symbols[name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()] else {
            return fallback
        }
        return symbol
    }

    /// A name this build knows. The view does not need it — `symbol(for:)` answers — but a test does,
    /// and so does anything that wants to say "that icon is not one of the spec's".
    static func knows(_ name: String?) -> Bool {
        guard let name else { return false }
        return symbols[name.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()] != nil
    }
}

/// One icon at a size, in the card's own ink.
struct BlocksIcon: View {
    let name: String?
    let theme: CardTheme
    var size: CGFloat = 12
    var tint: Color?

    var body: some View {
        Image(systemName: BlocksIcons.symbol(for: name))
            .font(.system(size: size, weight: .semibold))
            .foregroundStyle(tint ?? theme.mutedInk)
            // The icon is decoration under a label that already says the thing; VoiceOver reads the
            // label, not "circle fill".
            .accessibilityHidden(true)
    }
}
