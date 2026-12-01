import SwiftUI

/// `chart` and `heatmap`: the two blocks whose whole point is a shape.
///
/// Everything is drawn with `Path`: no charting dependency, no `Canvas` (a `Canvas` renders out of the
/// accessibility tree and cannot be measured the way a `Path` in a `GeometryReader` can), so a chart
/// is a handful of shapes in a frame the layout already gives it.
///
/// Three rules the data imposes:
///
/// * **a `null` is a gap.** A series with a missing month draws a line that stops, not a line that
///   guesses; `stacked` and `bar` simply have no bar there.
/// * **the axis always includes zero** where zero means something (bars, areas, stacked), so a bar
///   chart cannot make 41 and 43 look like a doubling.
/// * **no number is invented.** Labels come from `x`, names from `series`, and a value that is not
///   there is not drawn — not as a zero, not as a dash inside the plot.

// MARK: - Shared geometry

/// Where a value sits in a plot: one place for the axis arithmetic, so the line, the bars and the
/// area cannot disagree about the same number.
struct BlocksAxis {
    let minValue: Double
    let maxValue: Double
    /// How many slots along x: the longest series, or the number of labels.
    let count: Int

    init(series: [BlocksBlock.ChartSeries], labels: Int, includesZero: Bool) {
        var low = 0.0
        var high = 0.0
        var seen = false
        for line in series {
            for value in line.data.compactMap({ $0 }) {
                if !seen {
                    low = value
                    high = value
                    seen = true
                } else {
                    low = Swift.min(low, value)
                    high = Swift.max(high, value)
                }
            }
        }
        if !seen {
            low = 0
            high = 1
        }
        if includesZero {
            low = Swift.min(0, low)
            high = Swift.max(0, high)
        }
        if low == high {
            // A flat series still needs a span, or every point lands on one line and a division by
            // zero takes the renderer with it.
            high = low + 1
        }
        self.minValue = low
        self.maxValue = high
        let longest = series.map(\.data.count).max() ?? 0
        self.count = Swift.max(1, Swift.max(longest, labels))
    }

    var span: Double { maxValue - minValue }

    func y(_ value: Double, height: CGFloat) -> CGFloat {
        let fraction = (value - minValue) / span
        return height - CGFloat(fraction) * height
    }

    func slot(_ width: CGFloat) -> CGFloat { width / CGFloat(count) }

    /// The centre of slot `index` — where a line's point and a dot live.
    func centre(_ index: Int, width: CGFloat) -> CGFloat {
        slot(width) * (CGFloat(index) + 0.5)
    }
}

enum BlocksPalette {
    /// Series colours, derived from the card's own tokens rather than declared anywhere: the accent,
    /// the ink and the muted ink, plus two opacities of the accent. A sixth series is the accent
    /// again — a chart with six lines is unreadable whatever the colours.
    static func colour(_ index: Int, _ theme: CardTheme) -> Color {
        switch index % 5 {
        case 0: return theme.accent
        case 1: return theme.ink.opacity(0.75)
        case 2: return theme.accent.opacity(0.5)
        case 3: return theme.mutedInk
        case 4: return theme.danger.opacity(0.7)
        default: return theme.accent
        }
    }
}

// MARK: - Chart

struct BlocksChartView: View {
    let chart: BlocksBlock.Chart
    let theme: CardTheme

    private var axis: BlocksAxis {
        let includesZero = [.bar, .stacked, .area, .combo, .hbar].contains(chart.kind)
        return BlocksAxis(series: chart.series, labels: chart.x.count, includesZero: includesZero)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            if let title = chart.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if chart.series.isEmpty {
                Text(verbatim: "This chart came with no numbers.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else if chart.kind == .pie || chart.kind == .donut {
                BlocksPieChart(chart: chart, theme: theme)
            } else if chart.kind == .hbar {
                BlocksHorizontalBars(chart: chart, axis: axis, theme: theme)
            } else {
                BlocksCartesianChart(chart: chart, axis: axis, theme: theme)
                    .frame(height: 132)
            }

            legend

            if let source = chart.source {
                Text(verbatim: source)
                    .font(.system(size: 9.5))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var seriesNames: [String] {
        chart.series.compactMap { $0.name }
    }

    /// Names when there are several series; a single series is named by the chart's title, so a
    /// one-line legend would only repeat it.
    @ViewBuilder
    private var legend: some View {
        if chart.series.count > 1, !seriesNames.isEmpty {
            HStack(spacing: 9) {
                ForEach(Array(seriesNames.enumerated()), id: \.offset) { index, name in
                    HStack(spacing: 4) {
                        Circle()
                            .fill(BlocksPalette.colour(index, theme))
                            .frame(width: 6, height: 6)
                        Text(verbatim: name)
                            .font(.system(size: 9.5))
                            .foregroundStyle(theme.mutedInk)
                            .lineLimit(1)
                    }
                }
                Spacer(minLength: 0)
            }
        }
    }
}

/// Line, area, bar, stacked and combo on a cartesian plane.
struct BlocksCartesianChart: View {
    let chart: BlocksBlock.Chart
    let axis: BlocksAxis
    let theme: CardTheme

    var body: some View {
        VStack(spacing: 4) {
            GeometryReader { geometry in
                ZStack(alignment: .topLeading) {
                    gridlines(geometry.size)
                    plot(geometry.size)
                }
            }

            labels
        }
    }

    private func gridlines(_ size: CGSize) -> some View {
        Path { path in
            for step in 0...3 {
                let fraction = CGFloat(step) / 3
                let y = size.height * fraction
                path.move(to: CGPoint(x: 0, y: y))
                path.addLine(to: CGPoint(x: size.width, y: y))
            }
        }
        .stroke(theme.border.opacity(0.7), lineWidth: 0.5)
    }

    @ViewBuilder
    private func plot(_ size: CGSize) -> some View {
        switch chart.kind {
        case .line:
            lines(size, filled: false)
        case .area, .stacked:
            lines(size, filled: true)
        case .combo:
            // The first series as bars, the rest as lines — over each other, not beside each other.
            ZStack(alignment: .topLeading) {
                bars(size, stacked: false)
                lines(size, filled: false)
            }
        default:
            bars(size, stacked: chart.kind == .stacked)
        }
    }

    // MARK: Lines

    private func lines(_ size: CGSize, filled: Bool) -> some View {
        ZStack(alignment: .topLeading) {
            ForEach(Array(chart.series.enumerated()), id: \.offset) { index, line in
                let colour = chart.tone == "change" && chart.series.count == 1
                    ? changeColour(line)
                    : BlocksPalette.colour(index, theme)

                if filled {
                    areaPath(line, size)
                        .fill(colour.opacity(0.14))
                }

                linePath(line, size)
                    .stroke(colour, style: StrokeStyle(lineWidth: 1.7, lineCap: .round, lineJoin: .round))

                if line.data.count <= 14 {
                    dots(line, size, colour)
                }
            }
        }
    }

    /// `tone: "change"` colours one line by whether the last value beat the first: the spec's only
    /// use of tone, and the reason the colour is decided from the data rather than from the index.
    private func changeColour(_ line: BlocksBlock.ChartSeries) -> Color {
        let values = line.data.compactMap { $0 }
        guard let first = values.first, let last = values.last else { return theme.accent }
        if last > first { return theme.accent }
        if last < first { return theme.danger }
        return theme.mutedInk
    }

    private func linePath(_ line: BlocksBlock.ChartSeries, _ size: CGSize) -> Path {
        var path = Path()
        var started = false
        for (index, value) in line.data.enumerated() {
            guard let value else {
                // A gap ends the run: the next point starts a new one rather than bridging the hole.
                started = false
                continue
            }
            let point = CGPoint(x: axis.centre(index, width: size.width),
                                y: axis.y(value, height: size.height))
            if started {
                path.addLine(to: point)
            } else {
                path.move(to: point)
                started = true
            }
        }
        return path
    }

    private func areaPath(_ line: BlocksBlock.ChartSeries, _ size: CGSize) -> Path {
        var path = Path()
        let baseline = axis.y(Swift.max(0, axis.minValue), height: size.height)
        var run: [CGPoint] = []
        func flush() {
            guard run.count >= 1, let first = run.first, let last = run.last else { return }
            path.move(to: CGPoint(x: first.x, y: baseline))
            for point in run { path.addLine(to: point) }
            path.addLine(to: CGPoint(x: last.x, y: baseline))
            path.closeSubpath()
            run = []
        }
        for (index, value) in line.data.enumerated() {
            guard let value else {
                flush()
                continue
            }
            run.append(CGPoint(x: axis.centre(index, width: size.width),
                               y: axis.y(value, height: size.height)))
        }
        flush()
        return path
    }

    private func dots(_ line: BlocksBlock.ChartSeries, _ size: CGSize, _ colour: Color) -> some View {
        ForEach(Array(line.data.enumerated()), id: \.offset) { index, value in
            if let value {
                Circle()
                    .fill(colour)
                    .frame(width: 3.6, height: 3.6)
                    .position(x: axis.centre(index, width: size.width),
                              y: axis.y(value, height: size.height))
            }
        }
    }

    // MARK: Bars

    private func bars(_ size: CGSize, stacked: Bool) -> some View {
        let slot = axis.slot(size.width)
        let seriesCount = Swift.max(1, chart.series.count)
        let width = stacked
            ? Swift.max(2, slot * 0.62)
            : Swift.max(1.5, slot * 0.68 / CGFloat(seriesCount))

        return ZStack(alignment: .topLeading) {
            ForEach(Array(chart.series.enumerated()), id: \.offset) { index, line in
                ForEach(Array(line.data.enumerated()), id: \.offset) { position, value in
                    if let value {
                        let base = stacked ? baseline(of: position, upTo: index) : 0
                        let top = base + value
                        let x = stacked
                            ? axis.centre(position, width: size.width) - width / 2
                            : axis.centre(position, width: size.width) - slot * 0.34 + CGFloat(index) * width
                        Rectangle()
                            .fill(BlocksPalette.colour(index, theme))
                            .frame(width: width,
                                   height: Swift.max(1, abs(axis.y(top, height: size.height)
                                                           - axis.y(base, height: size.height))))
                            .position(x: x + width / 2,
                                      y: Swift.min(axis.y(top, height: size.height),
                                                   axis.y(base, height: size.height))
                                          + Swift.max(1, abs(axis.y(top, height: size.height)
                                                             - axis.y(base, height: size.height))) / 2)
                    }
                }
            }
        }
    }

    /// What the stacks below `index` already filled at `position`.
    private func baseline(of position: Int, upTo index: Int) -> Double {
        var total = 0.0
        for line in chart.series.prefix(index) {
            if position < line.data.count, let value = line.data[position] {
                total += value
            }
        }
        return total
    }

    // MARK: Labels

    @ViewBuilder
    private var labels: some View {
        if chart.x.isEmpty {
            EmptyView()
        } else if chart.x.count <= 8 {
            HStack(spacing: 2) {
                ForEach(Array(chart.x.enumerated()), id: \.offset) { _, label in
                    Text(verbatim: label)
                        .font(.system(size: 8.5))
                        .foregroundStyle(theme.mutedInk)
                        .lineLimit(1)
                        .minimumScaleFactor(0.7)
                        .frame(maxWidth: .infinity)
                }
            }
        } else {
            HStack {
                Text(verbatim: chart.x.first ?? "")
                    .font(.system(size: 8.5))
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(1)
                Spacer(minLength: 0)
                Text(verbatim: chart.x.last ?? "")
                    .font(.system(size: 8.5))
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(1)
            }
        }
    }
}

/// `hbar`: a ranking, one row per label, longest first is the bot's job — this draws them in the
/// order it was given.
struct BlocksHorizontalBars: View {
    let chart: BlocksBlock.Chart
    let axis: BlocksAxis
    let theme: CardTheme

    private var rows: Int {
        Swift.max(chart.x.count, chart.series.first?.data.count ?? 0)
    }

    private var peak: Double {
        let values = chart.series.flatMap { $0.data.compactMap { $0 } }.map { abs($0) }
        return Swift.max(1, values.max() ?? 1)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            ForEach(0..<rows, id: \.self) { index in
                HStack(alignment: .center, spacing: 6) {
                    Text(verbatim: label(index))
                        .font(.system(size: 10))
                        .foregroundStyle(theme.mutedInk)
                        .lineLimit(1)
                        .frame(width: 74, alignment: .leading)

                    GeometryReader { geometry in
                        ZStack(alignment: .leading) {
                            Capsule().fill(theme.canvas)
                            Capsule()
                                .fill(BlocksPalette.colour(0, theme))
                                .frame(width: Swift.max(2, geometry.size.width * fraction(index)))
                        }
                    }
                    .frame(height: 8)

                    Text(verbatim: valueText(index))
                        .font(.system(size: 10, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(theme.ink)
                        .lineLimit(1)
                        .frame(width: 52, alignment: .trailing)
                }
            }
        }
    }

    private func label(_ index: Int) -> String {
        guard index < chart.x.count else { return "" }
        return chart.x[index]
    }

    private func value(_ index: Int) -> Double? {
        guard let first = chart.series.first, index < first.data.count else { return nil }
        return first.data[index]
    }

    private func fraction(_ index: Int) -> CGFloat {
        guard let value = value(index) else { return 0 }
        return CGFloat(Swift.min(1, abs(value) / peak))
    }

    private func valueText(_ index: Int) -> String {
        guard let value = value(index) else { return "—" }
        let unit = chart.unit.map { " " + $0 } ?? ""
        return BlocksFormat.display(value) + unit
    }
}

/// `pie` and `donut`: one series, sliced by its own values.
struct BlocksPieChart: View {
    let chart: BlocksBlock.Chart
    let theme: CardTheme

    private var values: [Double] {
        (chart.series.first?.data ?? []).map { abs($0 ?? 0) }
    }

    private var total: Double {
        Swift.max(0.0001, values.reduce(0, +))
    }

    /// One entry per slice, with the angles worked out once: a `ForEach` body may not accumulate
    /// across its own iterations, so the running angle is computed before any view is built.
    private var wedges: [(index: Int, start: Double, sweep: Double)] {
        var out: [(index: Int, start: Double, sweep: Double)] = []
        var angle = -90.0
        for (index, value) in values.enumerated() {
            let sweep = Swift.max(0.5, value / total * 360)
            out.append((index: index, start: angle, sweep: sweep))
            angle += sweep
        }
        return out
    }

    var body: some View {
        HStack(alignment: .center, spacing: 12) {
            GeometryReader { geometry in
                let side = Swift.min(geometry.size.width, geometry.size.height)
                ZStack {
                    slices(side)
                }
                .frame(width: side, height: side)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
            .frame(width: 116, height: 116)

            VStack(alignment: .leading, spacing: 4) {
                ForEach(Array(values.enumerated()), id: \.offset) { index, value in
                    HStack(spacing: 5) {
                        Circle()
                            .fill(BlocksPalette.colour(index, theme))
                            .frame(width: 6, height: 6)

                        Text(verbatim: index < chart.x.count ? chart.x[index] : "—")
                            .font(.system(size: 9.5))
                            .foregroundStyle(theme.ink)
                            .lineLimit(1)

                        Spacer(minLength: 4)

                        Text(verbatim: BlocksFormat.display(value / total * 100) + "%")
                            .font(.system(size: 9.5, weight: .medium))
                            .monospacedDigit()
                            .foregroundStyle(theme.mutedInk)
                    }
                }
                Spacer(minLength: 0)
            }
        }
    }

    private func slices(_ side: CGFloat) -> some View {
        let radius = side / 2
        let centre = CGPoint(x: radius, y: radius)

        return ZStack {
            ForEach(Array(wedges.enumerated()), id: \.offset) { _, wedge in
                slicePath(centre: centre,
                          radius: radius,
                          start: wedge.start,
                          sweep: wedge.sweep,
                          donut: chart.kind == .donut)
                    .fill(BlocksPalette.colour(wedge.index, theme),
                          style: FillStyle(eoFill: chart.kind == .donut))
            }
        }
    }

    private func slicePath(centre: CGPoint, radius: CGFloat, start: Double, sweep: Double, donut: Bool) -> Path {
        let finish = start + Swift.min(359.99, sweep)
        var path = Path()
        path.move(to: centre)
        path.addArc(center: centre,
                    radius: radius,
                    startAngle: .degrees(start),
                    endAngle: .degrees(finish),
                    clockwise: false)
        path.closeSubpath()

        if donut {
            // An even-odd fill of the slice plus a hole: a donut without an extra ring shape.
            path.addEllipse(in: CGRect(x: centre.x - radius * 0.58,
                                       y: centre.y - radius * 0.58,
                                       width: radius * 1.16,
                                       height: radius * 1.16))
        }
        return path
    }
}

// MARK: - Heatmap

struct BlocksHeatmapView: View {
    let heatmap: BlocksBlock.Heatmap
    let theme: CardTheme

    private var values: [[Double?]] {
        heatmap.values
    }

    private var magnitude: Double {
        let all = values.flatMap { $0.compactMap { $0 } }.map { abs($0) }
        return Swift.max(0.0001, all.max() ?? 1)
    }

    private var lowest: Double {
        values.flatMap { $0.compactMap { $0 } }.min() ?? 0
    }

    private var highest: Double {
        values.flatMap { $0.compactMap { $0 } }.max() ?? 1
    }

    private var columnCount: Int {
        Swift.max(heatmap.cols.count, values.map(\.count).max() ?? 0)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let title = heatmap.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if values.isEmpty {
                Text(verbatim: "This heatmap came with no values.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(values.enumerated()), id: \.offset) { rowIndex, row in
                    HStack(spacing: 3) {
                        Text(verbatim: rowIndex < heatmap.rows.count ? heatmap.rows[rowIndex] : "")
                            .font(.system(size: 9.5))
                            .foregroundStyle(theme.mutedInk)
                            .lineLimit(1)
                            .frame(width: 62, alignment: .leading)

                        ForEach(0..<columnCount, id: \.self) { column in
                            cell(column < row.count ? row[column] : nil)
                        }
                    }
                }

                if !heatmap.cols.isEmpty {
                    HStack(spacing: 3) {
                        Spacer(minLength: 62)
                        ForEach(Array(heatmap.cols.enumerated()), id: \.offset) { _, label in
                            Text(verbatim: label)
                                .font(.system(size: 8.5))
                                .foregroundStyle(theme.mutedInk)
                                .lineLimit(1)
                                .minimumScaleFactor(0.7)
                                .frame(maxWidth: .infinity)
                        }
                    }
                }
            }
        }
    }

    private func spoken(_ value: Double) -> String {
        BlocksFormat.display(value) + (heatmap.unit.map { " " + $0 } ?? "")
    }

    private func cell(_ value: Double?) -> some View {
        VStack(spacing: 1) {
            RoundedRectangle(cornerRadius: 3, style: .continuous)
                .fill(tint(value))
                .frame(height: 18)

            if let value, columnCount <= 8 {
                Text(verbatim: BlocksFormat.display(value))
                    .font(.system(size: 7.5))
                    .monospacedDigit()
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(1)
                    .minimumScaleFactor(0.6)
            }
        }
        .frame(maxWidth: .infinity)
        .accessibilityLabel(Text(verbatim: value.map(spoken) ?? "no value"))
    }

    private func tint(_ value: Double?) -> Color {
        guard let value else { return theme.canvas }
        if heatmap.diverging {
            let strength = Swift.min(1, abs(value) / magnitude)
            let colour = value < 0 ? theme.danger : theme.accent
            return colour.opacity(0.16 + 0.72 * strength)
        }
        let span = Swift.max(0.0001, highest - lowest)
        let strength = Swift.min(1, Swift.max(0, (value - lowest) / span))
        return theme.accent.opacity(0.10 + 0.72 * strength)
    }
}

// MARK: - Sparkline

/// The little trend a KPI carries. No axes, no labels: it is a shape beside a number that already
/// says what the number is.
struct BlocksSparkline: View {
    let values: [Double]
    let tint: Color

    var body: some View {
        GeometryReader { geometry in
            let low = values.min() ?? 0
            let high = values.max() ?? 1
            let span = Swift.max(0.0001, high - low)
            Path { path in
                for (index, value) in values.enumerated() {
                    let x = values.count <= 1
                        ? geometry.size.width / 2
                        : geometry.size.width * CGFloat(index) / CGFloat(values.count - 1)
                    let y = geometry.size.height * (1 - CGFloat((value - low) / span))
                    if index == 0 {
                        path.move(to: CGPoint(x: x, y: y))
                    } else {
                        path.addLine(to: CGPoint(x: x, y: y))
                    }
                }
            }
            .stroke(tint, style: StrokeStyle(lineWidth: 1.3, lineCap: .round, lineJoin: .round))
        }
    }
}
