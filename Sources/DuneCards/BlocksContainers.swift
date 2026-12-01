import SwiftUI

/// The six containers.
///
/// A container's job is layout, and layout is the one thing the Mac and the phone may legitimately do
/// differently: `row` and `columns` sit side by side on a desk and stack on a phone, because three
/// 90-point columns on a phone are three unreadable columns. What is *inside* them is the same view
/// either way, which is what keeps the two surfaces honest.
///
/// `depth` is how many containers deep the drawing already is. Past `BlocksBlockView.maximumDepth`
/// the children are stacked flat: a document can nest as much as its own size allows, and a view that
/// recurses on the document's word alone is a view that can be made to hang.

// MARK: - Section

struct BlocksSectionView: View {
    let section: BlocksBlock.Section
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int

    @State private var folded: Bool

    init(section: BlocksBlock.Section,
         theme: CardTheme,
         onSend: ((String) -> Void)?,
         depth: Int) {
        self.section = section
        self.theme = theme
        self.onSend = onSend
        self.depth = depth
        _folded = State(initialValue: section.collapsed)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if section.title != nil {
                Button {
                    withAnimation(.easeOut(duration: 0.14)) { folded.toggle() }
                } label: {
                    HStack(spacing: 5) {
                        if let title = section.title {
                            Text(verbatim: title)
                                .font(.system(size: 12, weight: .semibold))
                                .foregroundStyle(theme.ink)
                                .lineLimit(2)
                                .multilineTextAlignment(.leading)
                                .fixedSize(horizontal: false, vertical: true)
                        }

                        Spacer(minLength: 0)

                        Image(systemName: folded ? "chevron.down" : "chevron.up")
                            .font(.system(size: 9, weight: .bold))
                            .foregroundStyle(theme.mutedInk)
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(Text(verbatim: folded ? "Show \(section.title ?? "section")" : "Hide \(section.title ?? "section")"))
            }

            if !folded {
                VStack(alignment: .leading, spacing: 8) {
                    BlocksChildrenView(children: section.children,
                                       theme: theme,
                                       onSend: onSend,
                                       depth: depth + 1)
                }
            }
        }
        .padding(10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .fill(theme.canvas)
        )
        .overlay(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
    }
}

/// A container's children, drawn in order — the one place every container agrees.
struct BlocksChildrenView: View {
    let children: [BlocksBlock]
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int = 0

    var body: some View {
        if children.isEmpty {
            EmptyView()
        } else {
            ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                BlocksBlockView(block: child, theme: theme, onSend: onSend, depth: depth)
            }
        }
    }
}

// MARK: - Row, grid, columns

struct BlocksRowView: View {
    let children: [BlocksBlock]
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int

    @Environment(\.horizontalSizeClass) private var sizeClass

    private var stacked: Bool { sizeClass == .compact || depth >= BlocksBlockView.maximumDepth }

    var body: some View {
        Group {
            if stacked {
                VStack(alignment: .leading, spacing: 8) {
                    BlocksChildrenView(children: children, theme: theme, onSend: onSend, depth: depth + 1)
                }
            } else {
                HStack(alignment: .top, spacing: 10) {
                    ForEach(Array(children.prefix(3).enumerated()), id: \.offset) { _, child in
                        BlocksBlockView(block: child, theme: theme, onSend: onSend, depth: depth + 1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }
}

struct BlocksGridView: View {
    let children: [BlocksBlock]
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int

    private var columns: [GridItem] {
        [GridItem(.flexible(), spacing: 8, alignment: .top),
         GridItem(.flexible(), spacing: 8, alignment: .top)]
    }

    var body: some View {
        Group {
            if depth >= BlocksBlockView.maximumDepth {
                VStack(alignment: .leading, spacing: 8) {
                    BlocksChildrenView(children: children, theme: theme, onSend: onSend, depth: depth + 1)
                }
            } else {
                LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                    ForEach(Array(children.enumerated()), id: \.offset) { _, child in
                        BlocksBlockView(block: child, theme: theme, onSend: onSend, depth: depth + 1)
                    }
                }
            }
        }
    }
}

struct BlocksColumnsView: View {
    let children: [BlocksBlock]
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int

    @Environment(\.horizontalSizeClass) private var sizeClass

    private var stacked: Bool { sizeClass == .compact || depth >= BlocksBlockView.maximumDepth }

    var body: some View {
        Group {
            if stacked {
                VStack(alignment: .leading, spacing: 10) {
                    BlocksChildrenView(children: children, theme: theme, onSend: onSend, depth: depth + 1)
                }
            } else {
                HStack(alignment: .top, spacing: 12) {
                    ForEach(Array(children.prefix(3).enumerated()), id: \.offset) { _, child in
                        BlocksBlockView(block: child, theme: theme, onSend: onSend, depth: depth + 1)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }
}

// MARK: - Tabs

struct BlocksTabsView: View {
    let tabs: [BlocksBlock.Tab]
    let theme: CardTheme
    let onSend: ((String) -> Void)?
    var depth: Int

    @State private var selected = 0

    private var current: BlocksBlock.Tab? {
        guard !tabs.isEmpty else { return nil }
        return tabs[min(max(0, selected), tabs.count - 1)]
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if tabs.isEmpty {
                Text(verbatim: "This answer names no tabs.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 6) {
                        ForEach(Array(tabs.enumerated()), id: \.offset) { index, tab in
                            Button {
                                selected = index
                            } label: {
                                Text(verbatim: tab.label)
                                    .font(.system(size: 11.5, weight: index == selected ? .semibold : .regular))
                                    .lineLimit(1)
                                    .foregroundStyle(index == selected ? theme.accentInk : theme.ink)
                                    .padding(.horizontal, 10)
                                    .padding(.vertical, 5)
                                    .background(
                                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                            .fill(index == selected ? theme.accent : theme.canvas)
                                    )
                                    .overlay(
                                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                            .strokeBorder(theme.border, lineWidth: 1)
                                    )
                                    .contentShape(RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous))
                            }
                            .buttonStyle(.plain)
                            .accessibilityLabel(Text(verbatim: tab.label))
                            .accessibilityValue(Text(verbatim: index == selected ? "selected" : ""))
                        }
                    }
                    .padding(.vertical, 1)
                }

                if let current {
                    VStack(alignment: .leading, spacing: 8) {
                        BlocksChildrenView(children: current.children,
                                           theme: theme,
                                           onSend: onSend,
                                           depth: depth + 1)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - Include

/// A tool board embedded by id.
///
/// The board is fetched by the surface that owns boards (`GenUICard`), not by a card: a card is one
/// document with one route behind it, and reaching a second one from inside it would be a second
/// transport in the renderer. So the block says what it is, plainly, and the answer around it stays
/// readable.
struct BlocksIncludeView: View {
    let id: String
    let theme: CardTheme

    var body: some View {
        BlocksPanel(theme: theme, fill: theme.canvas, radius: theme.radiusControl) {
            HStack(spacing: 7) {
                Image(systemName: "rectangle.on.rectangle")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(theme.mutedInk)
                    .accessibilityHidden(true)

                Text(verbatim: id.isEmpty ? "A board is embedded here." : "The board `\(id)` is embedded here.")
                    .font(.system(size: 11.5))
                    .foregroundStyle(theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)

                Spacer(minLength: 0)
            }
        }
    }
}
