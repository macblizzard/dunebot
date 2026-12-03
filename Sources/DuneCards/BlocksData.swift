import SwiftUI

/// The data blocks: a table of facts, a ranking, a set of numbers, a schedule, a diagram of stages.
///
/// These read instead of drawing: they are what a bot reaches for when the answer *is* the numbers.
/// So the rules here are about legibility rather than shape — a value wraps instead of truncating, a
/// table's columns share the width, and a highlighted row or column is tinted *and* named so the
/// emphasis is not only a colour.

// MARK: - KPIs

struct BlocksKPIsView: View {
    let items: [BlocksBlock.KPI]
    let theme: CardTheme

    private var columns: [GridItem] {
        [GridItem(.adaptive(minimum: 104), spacing: 8, alignment: .top)]
    }

    var body: some View {
        if items.isEmpty {
            EmptyView()
        } else {
            LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                ForEach(Array(items.prefix(4).enumerated()), id: \.offset) { _, item in
                    VStack(alignment: .leading, spacing: 4) {
                        BlocksStatView(stat: BlocksBlock.Stat(label: item.label,
                                                             value: item.value,
                                                             unit: item.unit,
                                                             change: item.change,
                                                             changeUnit: item.changeUnit),
                                       theme: theme)

                        if item.trend.count >= 2 {
                            BlocksSparkline(values: item.trend,
                                            tint: (item.change ?? 0) < 0 ? theme.danger : theme.accent)
                                .frame(height: 20)
                                .accessibilityHidden(true)
                        }
                    }
                    .padding(9)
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
        }
    }
}

// MARK: - Table

struct BlocksTableView: View {
    let table: BlocksBlock.Table
    let theme: CardTheme

    private var columnCount: Int {
        Swift.max(table.columns.count, table.rows.map(\.count).max() ?? 0)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let caption = table.caption {
                Text(verbatim: caption)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            if columnCount == 0 || table.rows.isEmpty {
                Text(verbatim: "This table came with no rows.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                // A table is the one block that can genuinely be wider than the card: eight columns
                // of a sentence each do not fit 720 pt, and squeezing them into eight slivers is not
                // a table any more. So it scrolls sideways *inside* the card, and never wider than
                // the card on its own — the card keeps the column's width and the overflow stays in
                // this one block instead of stretching the whole message.
                ScrollView(.horizontal, showsIndicators: false) {
                    grid
                        .containerRelativeFrame(.horizontal) { length, _ in
                            Swift.max(length, CGFloat(columnCount) * 104)
                        }
                }
            }
        }
    }

    /// The header and the rows as one grid, at whatever width the enclosing scroll view settles on:
    /// the card's width when the columns fit, and their own minimums when they do not.
    private var grid: some View {
        VStack(spacing: 0) {
            header

            ForEach(Array(table.rows.enumerated()), id: \.offset) { index, row in
                HStack(spacing: 6) {
                    ForEach(0..<columnCount, id: \.self) { column in
                        cell(column < row.count ? row[column] : "",
                             column: column,
                             row: index)
                    }
                }
                .padding(.vertical, 5)
                .padding(.horizontal, 6)
                .background(rowFill(index))
            }
        }
        .overlay(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
        .clipShape(RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous))
    }

    private var header: some View {
        HStack(spacing: 6) {
            ForEach(0..<columnCount, id: \.self) { column in
                Text(verbatim: column < table.columns.count ? table.columns[column] : "")
                    .font(.system(size: 9.5, weight: .semibold))
                    .textCase(.uppercase)
                    .tracking(0.4)
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .padding(.vertical, 5)
        .padding(.horizontal, 6)
        .background(theme.canvas)
    }

    private func cell(_ text: String, column: Int, row: Int) -> some View {
        let highlighted = table.highlightColumn == column || table.highlightRow == row
        return Text(verbatim: text)
            .font(.system(size: 11, weight: highlighted ? .semibold : .regular))
            .foregroundStyle(theme.ink)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            // A `Best` label on the highlighted column's own header would need a second pass; the
            // emphasis is the tint plus the weight, and VoiceOver hears which one it is.
            .accessibilityValue(Text(verbatim: highlighted ? "highlighted" : ""))
    }

    private func rowFill(_ index: Int) -> Color {
        if table.highlightRow == index { return theme.accent.opacity(0.10) }
        return index % 2 == 1 ? theme.canvas.opacity(0.55) : Color.clear
    }
}

// MARK: - List

struct BlocksListView: View {
    let list: BlocksBlock.List
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title = list.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if list.items.isEmpty {
                Text(verbatim: "This list is empty.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(list.items.enumerated()), id: \.offset) { index, item in
                    row(index: index, item: item)
                }
            }
        }
    }

    @ViewBuilder
    private func row(index: Int, item: BlocksBlock.ListItem) -> some View {
        let content = HStack(alignment: .top, spacing: 8) {
            if list.ranked {
                Text(verbatim: "\(index + 1)")
                    .font(.system(size: 10, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(theme.mutedInk)
                    .frame(width: 14, alignment: .trailing)
            }

            if let url = item.image {
                BlocksPicture(url: url, theme: theme, height: 30)
                    .frame(width: 44)
            } else if item.icon != nil {
                BlocksIcon(name: item.icon, theme: theme, size: 11, tint: theme.accent)
                    .frame(width: 14)
            }

            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: item.title)
                    .font(.system(size: 12, weight: .medium))
                    .foregroundStyle(theme.ink)
                    .fixedSize(horizontal: false, vertical: true)

                if let subtitle = item.subtitle {
                    Text(verbatim: subtitle)
                        .font(.system(size: 10.5))
                        .foregroundStyle(theme.mutedInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }

            Spacer(minLength: 4)

            if let value = item.value {
                Text(verbatim: value)
                    .font(.system(size: 11, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(theme.ink)
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)

        if let url = item.url {
            Link(destination: url) { content }
                .accessibilityLabel(Text(verbatim: item.title))
        } else if let run = item.run, let onSend {
            Button { onSend(run) } label: { content }
                .buttonStyle(.plain)
                .accessibilityLabel(Text(verbatim: item.title))
        } else {
            content
                .accessibilityElement(children: .combine)
        }
    }
}

// MARK: - Progress

struct BlocksProgressView: View {
    let progress: BlocksBlock.Progress
    let theme: CardTheme

    private var goal: Double { progress.goal > 0 ? progress.goal : 1 }

    private var fraction: Double {
        Swift.min(1, Swift.max(0, progress.value / goal))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                if let title = progress.title {
                    Text(verbatim: title)
                        .font(.system(size: 11.5, weight: .medium))
                        .foregroundStyle(theme.ink)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer(minLength: 0)

                Text(verbatim: BlocksFormat.display(progress.value)
                     + " / " + BlocksFormat.display(goal)
                     + (progress.unit.map { " " + $0 } ?? ""))
                    .font(.system(size: 10.5, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(1)
            }

            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(theme.canvas)
                    Capsule()
                        .fill(theme.accent)
                        .frame(width: Swift.max(3, geometry.size.width * CGFloat(fraction)))

                    // Checkpoints, ticked by a hairline: the labels live under the bar so a long list
                    // of them cannot cover the fill.
                    ForEach(Array(progress.steps.enumerated()), id: \.offset) { _, step in
                        let at = Swift.min(1, Swift.max(0, step.at / goal))
                        Rectangle()
                            .fill(theme.mutedInk.opacity(0.45))
                            .frame(width: 1)
                            .offset(x: geometry.size.width * CGFloat(at))
                    }
                }
            }
            .frame(height: 8)
            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))

            if !progress.steps.isEmpty {
                HStack(spacing: 4) {
                    ForEach(Array(progress.steps.enumerated()), id: \.offset) { _, step in
                        Text(verbatim: step.label)
                            .font(.system(size: 8.5))
                            .foregroundStyle(theme.mutedInk)
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: progress.title ?? "Progress"))
        .accessibilityValue(Text(verbatim: "\(BlocksFormat.display(progress.value)) of \(BlocksFormat.display(goal))"))
    }
}

// MARK: - Streak

struct BlocksStreakView: View {
    let streak: BlocksBlock.Streak
    let theme: CardTheme

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 5) {
                Text(verbatim: "\(streak.count)")
                    .font(.system(size: 24, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(theme.ink)

                Text(verbatim: streak.unit ?? "days")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)

                Spacer(minLength: 0)

                if let label = streak.label {
                    Text(verbatim: label)
                        .font(.system(size: 10.5))
                        .foregroundStyle(theme.mutedInk)
                        .lineLimit(1)
                }
            }

            if !streak.days.isEmpty {
                HStack(spacing: 4) {
                    ForEach(Array(streak.days.prefix(7).enumerated()), id: \.offset) { _, day in
                        VStack(spacing: 3) {
                            Text(verbatim: day.label)
                                .font(.system(size: 8.5))
                                .foregroundStyle(theme.mutedInk)
                                .lineLimit(1)

                            ZStack {
                                Circle()
                                    .fill(day.done ? theme.accent : theme.canvas)
                                    .frame(width: 16, height: 16)
                                Circle()
                                    .strokeBorder(day.today ? theme.accent : theme.border,
                                                  lineWidth: day.today ? 1.5 : 1)
                                    .frame(width: 16, height: 16)
                                if day.done {
                                    Image(systemName: "checkmark")
                                        .font(.system(size: 7.5, weight: .bold))
                                        .foregroundStyle(theme.accentInk)
                                }
                            }
                        }
                        .frame(maxWidth: .infinity)
                    }
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: "\(streak.count) \(streak.unit ?? "days") \(streak.label ?? "streak")"))
    }
}

// MARK: - Timeline

struct BlocksTimelineView: View {
    let timeline: BlocksBlock.Timeline
    let theme: CardTheme

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = timeline.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if timeline.groups.isEmpty {
                Text(verbatim: "This timeline has no stops.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(timeline.groups.enumerated()), id: \.offset) { _, group in
                    VStack(alignment: .leading, spacing: 5) {
                        Text(verbatim: group.label)
                            .font(.system(size: 10, weight: .semibold))
                            .textCase(.uppercase)
                            .tracking(0.4)
                            .foregroundStyle(theme.mutedInk)
                            .frame(maxWidth: .infinity, alignment: .leading)

                        ForEach(Array(group.items.enumerated()), id: \.offset) { _, item in
                            HStack(alignment: .top, spacing: 7) {
                                Text(verbatim: item.time ?? "")
                                    .font(.system(size: 10, weight: .medium))
                                    .monospacedDigit()
                                    .foregroundStyle(theme.mutedInk)
                                    .frame(width: 38, alignment: .leading)

                                ZStack(alignment: .top) {
                                    Capsule()
                                        .fill(theme.border)
                                        .frame(width: 1)
                                    Circle()
                                        .fill(theme.accent)
                                        .frame(width: 5, height: 5)
                                        .padding(.top, 2)
                                }
                                .frame(width: 6)
                                .frame(maxHeight: .infinity)

                                VStack(alignment: .leading, spacing: 1) {
                                    HStack(spacing: 4) {
                                        if item.icon != nil {
                                            BlocksIcon(name: item.icon, theme: theme, size: 9.5, tint: theme.mutedInk)
                                        }
                                        Text(verbatim: item.title)
                                            .font(.system(size: 11.5, weight: .medium))
                                            .foregroundStyle(theme.ink)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }

                                    if let place = item.place {
                                        Text(verbatim: place)
                                            .font(.system(size: 10))
                                            .foregroundStyle(theme.mutedInk)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }

                                    if let note = item.note {
                                        Text(verbatim: note)
                                            .font(.system(size: 10))
                                            .foregroundStyle(theme.mutedInk)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                                .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .accessibilityElement(children: .combine)
                        }
                    }
                }
            }
        }
    }
}

// MARK: - Flow

struct BlocksFlowView: View {
    let flow: BlocksBlock.Flow
    let theme: CardTheme

    private var downwards: Bool { (flow.direction ?? "").lowercased() == "down" }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let title = flow.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if flow.nodes.isEmpty {
                Text(verbatim: "This flow has no stages.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else if downwards {
                VStack(alignment: .leading, spacing: 5) {
                    ForEach(Array(flow.nodes.enumerated()), id: \.offset) { index, node in
                        nodeCard(node)
                        if index < flow.nodes.count - 1 {
                            Image(systemName: "chevron.down")
                                .font(.system(size: 9, weight: .bold))
                                .foregroundStyle(theme.mutedInk)
                                .padding(.leading, 12)
                                .accessibilityHidden(true)
                        }
                    }
                }
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(alignment: .top, spacing: 5) {
                        ForEach(Array(flow.nodes.enumerated()), id: \.offset) { index, node in
                            VStack(alignment: .leading, spacing: 5) {
                                nodeCard(node)
                            }
                            .frame(width: 128)

                            if index < flow.nodes.count - 1 {
                                Image(systemName: "chevron.right")
                                    .font(.system(size: 9, weight: .bold))
                                    .foregroundStyle(theme.mutedInk)
                                    .padding(.top, 18)
                                    .accessibilityHidden(true)
                            }
                        }
                    }
                }
            }

            if !flow.groups.isEmpty {
                HStack(spacing: 8) {
                    ForEach(Array(flow.groups.enumerated()), id: \.offset) { _, group in
                        Text(verbatim: group.count.map { "\(group.label) ×\($0)" } ?? group.label)
                            .font(.system(size: 9))
                            .foregroundStyle(theme.mutedInk)
                            .padding(.horizontal, 6)
                            .padding(.vertical, 2)
                            .background(Capsule().fill(theme.canvas))
                            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
                    }
                    Spacer(minLength: 0)
                }
            }
        }
    }

    private func nodeCard(_ node: BlocksBlock.FlowNode) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 4) {
                BlocksIcon(name: node.icon, theme: theme, size: 9.5, tint: theme.accent)
                Text(verbatim: node.label)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(theme.ink)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            if !node.holds.isEmpty {
                // The chips are what the stage holds, so they wrap rather than scroll: a stage with
                // four tokens is a stage with four tokens.
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(node.holds.prefix(8).enumerated()), id: \.offset) { _, chip in
                        Text(verbatim: chip)
                            .font(.system(size: 9))
                            .foregroundStyle(theme.ink)
                            .lineLimit(1)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 1.5)
                            .background(
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .fill(theme.canvas)
                            )
                    }
                }
            }

            if let note = node.note {
                Text(verbatim: note)
                    .font(.system(size: 9.5))
                    .foregroundStyle(theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .padding(7)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .fill(theme.canvas)
        )
        .overlay(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
        .accessibilityElement(children: .combine)
    }
}

// MARK: - Steps

struct BlocksStepsView: View {
    let steps: BlocksBlock.Steps
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let title = steps.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if steps.items.isEmpty {
                Text(verbatim: "This walkthrough has no steps.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(steps.items.prefix(12).enumerated()), id: \.offset) { index, item in
                    HStack(alignment: .top, spacing: 7) {
                        Text(verbatim: "\(index + 1)")
                            .font(.system(size: 9.5, weight: .semibold))
                            .monospacedDigit()
                            .foregroundStyle(theme.accentInk)
                            .frame(width: 16, height: 16)
                            .background(Circle().fill(theme.accent))

                        VStack(alignment: .leading, spacing: 2) {
                            Text(verbatim: item.title)
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(theme.ink)
                                .fixedSize(horizontal: false, vertical: true)

                            if let text = item.text {
                                BlocksTextView(text: text, theme: theme, size: 11)
                            }

                            if !item.holds.isEmpty {
                                Text(verbatim: item.holds.prefix(6).joined(separator: " · "))
                                    .font(.system(size: 9.5))
                                    .foregroundStyle(theme.mutedInk)
                                    .lineLimit(2)
                                    .fixedSize(horizontal: false, vertical: true)
                            }

                            if item.send, let onSend {
                                BlocksPressButton(label: "Send this step", prominent: false, theme: theme) {
                                    onSend(item.text ?? item.title)
                                }
                                .padding(.top, 2)
                            }

                            if let tick = item.tick, tick > 1 {
                                Text(verbatim: "repeated \(tick) times")
                                    .font(.system(size: 9))
                                    .foregroundStyle(theme.mutedInk)
                            }
                        }
                        .frame(maxWidth: .infinity, alignment: .leading)
                    }
                    .accessibilityElement(children: .contain)
                }
            }
        }
    }
}

// MARK: - Layers

struct BlocksLayersView: View {
    let layers: BlocksBlock.Layers
    let theme: CardTheme

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title = layers.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if layers.layers.isEmpty {
                Text(verbatim: "This stack has no layers.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                // Bottom first, the way the spec draws a stack: the ground is at the bottom of the
                // picture, so the last layer in the document is drawn at the top.
                ForEach(Array(layers.layers.reversed().enumerated()), id: \.offset) { offset, layer in
                    HStack(alignment: .center, spacing: 8) {
                        RoundedRectangle(cornerRadius: 4, style: .continuous)
                            .fill(tint(layer.tone, index: layers.layers.count - 1 - offset))
                            .frame(width: 22, height: 14)
                            .overlay(
                                RoundedRectangle(cornerRadius: 4, style: .continuous)
                                    .strokeBorder(theme.border, lineWidth: 1)
                            )

                        VStack(alignment: .leading, spacing: 1) {
                            Text(verbatim: layer.label)
                                .font(.system(size: 11.5, weight: .medium))
                                .foregroundStyle(theme.ink)
                                .fixedSize(horizontal: false, vertical: true)

                            if let note = layer.note {
                                Text(verbatim: note)
                                    .font(.system(size: 10))
                                    .foregroundStyle(theme.mutedInk)
                                    .fixedSize(horizontal: false, vertical: true)
                            }
                        }

                        Spacer(minLength: 0)
                    }
                    .padding(.vertical, 3)
                }
            }

            if let caption = layers.caption {
                Text(verbatim: caption)
                    .font(.system(size: 9.5))
                    .foregroundStyle(theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    /// A slab's tone, from the card's own ink: the accent at a depth's opacity, and a muted slab for
    /// a layer that named a grey. No tone is a new colour.
    private func tint(_ tone: String?, index: Int) -> Color {
        switch (tone ?? "").lowercased() {
        case "grey", "gray":
            return theme.mutedInk.opacity(0.35)
        case "amber", "accent":
            return theme.accent
        default:
            return theme.accent.opacity(Swift.max(0.28, 1 - Double(index) * 0.12))
        }
    }
}

// MARK: - Flip

struct BlocksFlipView: View {
    let flip: BlocksBlock.Flip
    let theme: CardTheme

    @State private var revealed: Set<Int> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            if let title = flip.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if flip.cards.isEmpty {
                Text(verbatim: "This set has no cards.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(flip.cards.prefix(12).enumerated()), id: \.offset) { index, card in
                    Button {
                        if revealed.contains(index) {
                            revealed.remove(index)
                        } else {
                            revealed.insert(index)
                        }
                    } label: {
                        VStack(alignment: .leading, spacing: 4) {
                            Text(verbatim: card.front)
                                .font(.system(size: 11.5, weight: .semibold))
                                .foregroundStyle(theme.ink)
                                .fixedSize(horizontal: false, vertical: true)

                            if revealed.contains(index) {
                                if let url = card.image {
                                    BlocksPicture(url: url, theme: theme, height: 84)
                                }

                                Text(verbatim: card.back)
                                    .font(.system(size: 11))
                                    .foregroundStyle(theme.mutedInk)
                                    .fixedSize(horizontal: false, vertical: true)
                            } else {
                                Text(verbatim: "Tap to see the answer")
                                    .font(.system(size: 9.5))
                                    .foregroundStyle(theme.mutedInk)
                            }
                        }
                        .padding(8)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .background(
                            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                .fill(theme.canvas)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                .strokeBorder(theme.border, lineWidth: 1)
                        )
                        .contentShape(RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous))
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel(Text(verbatim: revealed.contains(index) ? "\(card.front). \(card.back)" : card.front))
                }
            }
        }
    }
}
