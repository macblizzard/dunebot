import SwiftUI

/// The four blocks that ask something of the owner: a tick list, a form, a calculator and a
/// simulation.
///
/// Every one of them sends through `onSend` — the closure `CardView` builds out of the card's own
/// `onAction`, which is the same path a card button has always taken. Nothing here posts a turn of
/// its own: a tap composes the words, and the transcript's ordinary send carries them.
///
/// A surface that cannot send (`onSend == nil`, a quoted or forwarded message, a sheet in a test)
/// draws the same blocks as text: the questions, the answers, the numbers. The spec is explicit that
/// a read-only surface renders them rather than hiding them, and hiding a calculator because it
/// cannot send would lose the answer's only content.

// MARK: - Checklist

struct BlocksChecklistView: View {
    let checklist: BlocksBlock.Checklist
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    @State private var ticked: Set<Int> = []

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let title = checklist.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if checklist.items.isEmpty {
                Text(verbatim: "This list has no items.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ForEach(Array(checklist.items.enumerated()), id: \.offset) { index, item in
                    row(index: index, item: item)
                }
            }
        }
    }

    @ViewBuilder
    private func row(index: Int, item: BlocksBlock.ChecklistItem) -> some View {
        let done = ticked.contains(index)

        HStack(alignment: .top, spacing: 6) {
            ZStack {
                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .fill(done ? theme.accent : theme.canvas)
                    .frame(width: 13, height: 13)

                RoundedRectangle(cornerRadius: 3, style: .continuous)
                    .strokeBorder(done ? theme.accent : theme.border, lineWidth: 1)
                    .frame(width: 13, height: 13)

                if done {
                    Image(systemName: "checkmark")
                        .font(.system(size: 7.5, weight: .bold))
                        .foregroundStyle(theme.accentInk)
                } else if checklist.numbered {
                    Text(verbatim: "\(index + 1)")
                        .font(.system(size: 7, weight: .semibold))
                        .foregroundStyle(theme.mutedInk)
                }
            }
            .padding(.top, 1)

            VStack(alignment: .leading, spacing: 1) {
                Text(verbatim: item.text)
                    .font(.system(size: 11.5))
                    .foregroundStyle(theme.ink)
                    .strikethrough(done, color: theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)

                if let group = item.group {
                    Text(verbatim: group)
                        .font(.system(size: 9))
                        .foregroundStyle(theme.mutedInk)
                }
            }

            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .onTapGesture {
            guard let onSend else {
                // Read-only: the box is a mark, not a control, and a tap does nothing.
                return
            }
            if done {
                // Un-ticking is a correction of this surface's own state; it is not something to
                // tell the bot about, so no turn is posted.
                ticked.remove(index)
            } else {
                ticked.insert(index)
                // `checklist` has no `run` field: what the card names *is* the item, so that is what
                // travels, and the bot hears which line was ticked.
                onSend(item.text)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityValue(Text(verbatim: done ? "ticked" : "not ticked"))
    }
}

// MARK: - Form

struct BlocksFormView: View {
    let form: BlocksBlock.Form
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    @State private var texts: [String: String] = [:]
    @State private var numbers: [String: Double] = [:]
    @State private var choices: [String: String] = [:]
    @State private var sets: [String: Set<String>] = [:]

    init(form: BlocksBlock.Form, theme: CardTheme, onSend: ((String) -> Void)?) {
        self.form = form
        self.theme = theme
        self.onSend = onSend

        // Every field starts where the document put it: a form the bot pre-filled is a form the owner
        // confirms, not one he retypes.
        var texts: [String: String] = [:]
        var numbers: [String: Double] = [:]
        var choices: [String: String] = [:]
        var sets: [String: Set<String>] = [:]

        for field in form.fields {
            switch field.kind {
            case .slider:
                numbers[field.id] = field.value?.numberValue ?? field.min ?? 0
            case .select, .radio:
                if let value = field.value?.text { choices[field.id] = value }
            case .checkbox:
                if case .text(let value)? = field.value { sets[field.id] = [value] }
            case .text:
                if let value = field.value?.text { texts[field.id] = value }
            }
        }

        _texts = State(initialValue: texts)
        _numbers = State(initialValue: numbers)
        _choices = State(initialValue: choices)
        _sets = State(initialValue: sets)
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = form.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if form.fields.isEmpty {
                Text(verbatim: "This form has no fields.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else if let onSend {
                rows { field in
                    control(field)
                }

                BlocksPressButton(label: "Send", prominent: true, theme: theme) {
                    onSend(composed())
                }
                .padding(.top, 2)
                .accessibilityHint(Text(verbatim: "Sends your answers as a message"))
            } else {
                // Read-only: the questions and the answers it came with, as text.
                rows { field in
                    HStack(alignment: .firstTextBaseline, spacing: 6) {
                        Text(verbatim: field.label)
                            .font(.system(size: 11))
                            .foregroundStyle(theme.mutedInk)
                            .frame(width: 96, alignment: .leading)

                        Text(verbatim: display(field))
                            .font(.system(size: 11.5))
                            .foregroundStyle(theme.ink)
                            .fixedSize(horizontal: false, vertical: true)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    }
                }
            }
        }
    }

    /// The fields in order, each with the heading it starts — the spec's `group` is "a heading shared
    /// with the fields after it", so it is worked out here, once, rather than by comparing against a
    /// value a `ForEach` body cannot carry.
    private var groupedFields: [(heading: String?, field: BlocksBlock.FormField)] {
        var rows: [(heading: String?, field: BlocksBlock.FormField)] = []
        var previous: String?
        for field in form.fields {
            let heading = (field.group != nil && field.group != previous) ? field.group : nil
            if let group = field.group { previous = group }
            rows.append((heading: heading, field: field))
        }
        return rows
    }

    private func rows<Content: View>(@ViewBuilder control: @escaping (BlocksBlock.FormField) -> Content) -> some View {
        VStack(alignment: .leading, spacing: 7) {
            ForEach(Array(groupedFields.enumerated()), id: \.offset) { _, row in
                if let heading = row.heading {
                    Text(verbatim: heading)
                        .font(.system(size: 9.5, weight: .semibold))
                        .textCase(.uppercase)
                        .tracking(0.4)
                        .foregroundStyle(theme.mutedInk)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(.top, 2)
                }

                control(row.field)
            }
        }
    }

    @ViewBuilder
    private func control(_ field: BlocksBlock.FormField) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 4) {
                Text(verbatim: field.label)
                    .font(.system(size: 11, weight: .medium))
                    .foregroundStyle(theme.ink)
                    .fixedSize(horizontal: false, vertical: true)

                if field.required {
                    Text(verbatim: "*")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(theme.danger)
                }

                Spacer(minLength: 0)
            }

            switch field.kind {
            case .text:
                if field.multiline {
                    TextEditor(text: textBinding(field))
                        .font(.system(size: 11.5))
                        .foregroundStyle(theme.ink)
                        .scrollContentBackground(.hidden)
                        .frame(minHeight: 54)
                        .padding(4)
                        .background(
                            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                .fill(theme.canvas)
                        )
                        .overlay(
                            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                                .strokeBorder(theme.border, lineWidth: 1)
                        )
                        .accessibilityLabel(Text(verbatim: field.label))
                } else {
                    TextField(text: textBinding(field),
                              prompt: Text(verbatim: field.placeholder ?? "")) {
                        Text(verbatim: field.label)
                    }
                    .textFieldStyle(.plain)
                    .font(.system(size: 11.5))
                    .foregroundStyle(theme.ink)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 5)
                    .background(
                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                            .fill(theme.canvas)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                            .strokeBorder(theme.border, lineWidth: 1)
                    )
                }

            case .slider:
                HStack(spacing: 7) {
                    Slider(value: numberBinding(field),
                           in: (field.min ?? 0)...Swift.max(field.max ?? 100, (field.min ?? 0) + 0.0001),
                           step: Swift.max(0.0001, field.step ?? 1))
                        .tint(theme.accent)
                        .accessibilityLabel(Text(verbatim: field.label))

                    Text(verbatim: BlocksFormat.display(numbers[field.id] ?? field.value?.numberValue ?? 0)
                         + (field.unit.map { " " + $0 } ?? ""))
                        .font(.system(size: 10.5, weight: .medium))
                        .monospacedDigit()
                        .foregroundStyle(theme.mutedInk)
                        .frame(width: 58, alignment: .trailing)
                }

            case .radio, .select:
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(field.options.enumerated()), id: \.offset) { _, option in
                        optionRow(option,
                                  selected: (choices[field.id] ?? field.value?.text) == option.value) {
                            choices[field.id] = option.value
                        }
                    }
                }

            case .checkbox:
                VStack(alignment: .leading, spacing: 3) {
                    ForEach(Array(field.options.enumerated()), id: \.offset) { _, option in
                        optionRow(option,
                                  selected: sets[field.id]?.contains(option.value) ?? false,
                                  square: true) {
                            var chosen = sets[field.id] ?? []
                            if chosen.contains(option.value) {
                                chosen.remove(option.value)
                            } else {
                                chosen.insert(option.value)
                            }
                            sets[field.id] = chosen
                        }
                    }
                }
            }
        }
    }

    private func optionRow(_ option: BlocksBlock.FormOption,
                           selected: Bool,
                           square: Bool = false,
                           action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(alignment: .top, spacing: 6) {
                Image(systemName: square
                      ? (selected ? "checkmark.square.fill" : "square")
                      : (selected ? "largecircle.fill.circle" : "circle"))
                    .font(.system(size: 10.5))
                    .foregroundStyle(selected ? theme.accent : theme.mutedInk)
                    .padding(.top, 1)

                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: option.label)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.ink)
                        .fixedSize(horizontal: false, vertical: true)

                    if let note = option.note {
                        Text(verbatim: note)
                            .font(.system(size: 9.5))
                            .foregroundStyle(theme.mutedInk)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }

                Spacer(minLength: 0)
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(verbatim: option.label))
        .accessibilityValue(Text(verbatim: selected ? "selected" : ""))
    }

    // MARK: Values

    private func textBinding(_ field: BlocksBlock.FormField) -> Binding<String> {
        Binding(
            get: { texts[field.id] ?? (field.value?.text ?? "") },
            set: { texts[field.id] = $0 }
        )
    }

    private func numberBinding(_ field: BlocksBlock.FormField) -> Binding<Double> {
        Binding(
            get: { numbers[field.id] ?? field.value?.numberValue ?? field.min ?? 0 },
            set: { numbers[field.id] = $0 }
        )
    }

    /// What the field says now, as one line — the text a read-only surface draws and the line a sent
    /// form carries.
    private func display(_ field: BlocksBlock.FormField) -> String {
        switch field.kind {
        case .text:
            return texts[field.id] ?? field.value?.text ?? "—"
        case .slider:
            let value = numbers[field.id] ?? field.value?.numberValue ?? 0
            return BlocksFormat.display(value) + (field.unit.map { " " + $0 } ?? "")
        case .select, .radio:
            let chosen = choices[field.id] ?? field.value?.text ?? ""
            let label = field.options.first { $0.value == chosen }?.label ?? chosen
            return label.isEmpty ? "—" : label
        case .checkbox:
            let chosen = (sets[field.id] ?? []).sorted()
            let labels = chosen.map { value in
                field.options.first { $0.value == value }?.label ?? value
            }
            return labels.isEmpty ? "—" : labels.joined(separator: ", ")
        }
    }

    /// The message a Send posts: the form's title, then one line per answered field. Exactly the
    /// words the card named, so the bot can answer without guessing which field is which.
    private func composed() -> String {
        var lines: [String] = [form.title ?? "Form"]
        for field in form.fields {
            let answer = display(field)
            guard answer != "—" else {
                if !field.required { continue }
                lines.append("\(field.label): (not answered)")
                continue
            }
            lines.append("\(field.label): \(answer)")
        }
        return lines.joined(separator: "\n")
    }
}

// MARK: - Calculator

struct BlocksCalculatorView: View {
    let calculator: BlocksBlock.Calculator
    let theme: CardTheme

    @State private var values: [String: Double] = [:]

    init(calculator: BlocksBlock.Calculator, theme: CardTheme) {
        self.calculator = calculator
        self.theme = theme
        _values = State(initialValue: Dictionary(uniqueKeysWithValues: calculator.inputs.map { ($0.id, $0.value) }))
    }

    private var scope: [String: Double] {
        var scope = values
        for input in calculator.inputs { scope[input.id] = values[input.id] ?? input.value }
        return scope
    }

    /// The first formula this build could not evaluate, if any. One sentence, under the numbers: a
    /// formula that does not parse is a fact about the card, not something to hide behind an "—".
    private var refusal: String? {
        for output in calculator.outputs {
            if case .failure(let failure) = BlocksFormula.evaluate(output.formula, values: scope) {
                return failure.sentence
            }
        }
        return nil
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(calculator.inputs.prefix(6).enumerated()), id: \.offset) { _, input in
                VStack(alignment: .leading, spacing: 2) {
                    HStack(alignment: .firstTextBaseline, spacing: 5) {
                        Text(verbatim: input.label)
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(theme.ink)
                            .lineLimit(1)

                        Spacer(minLength: 0)

                        Text(verbatim: BlocksFormat.display(values[input.id] ?? input.value)
                             + (input.unit.map { " " + $0 } ?? ""))
                            .font(.system(size: 10.5, weight: .semibold))
                            .monospacedDigit()
                            .foregroundStyle(theme.mutedInk)
                    }

                    Slider(value: binding(for: input),
                           in: input.min...Swift.max(input.max, input.min + 0.0001),
                           step: Swift.max(0.0001, input.step))
                        .tint(theme.accent)
                        .accessibilityLabel(Text(verbatim: input.label))
                }
            }

            ForEach(Array(calculator.outputs.prefix(6).enumerated()), id: \.offset) { _, output in
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Text(verbatim: output.label)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.mutedInk)
                        .fixedSize(horizontal: false, vertical: true)

                    Spacer(minLength: 4)

                    Text(verbatim: outputText(output))
                        .font(.system(size: 13, weight: .semibold))
                        .monospacedDigit()
                        .foregroundStyle(theme.ink)
                        .lineLimit(1)
                }
                .accessibilityElement(children: .combine)
            }

            if let refusal {
                Text(verbatim: refusal)
                    .font(.system(size: 9.5))
                    .foregroundStyle(theme.danger)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }

            if let chart = chartBlock {
                BlocksChartView(chart: chart, theme: theme)
                    .padding(.top, 2)
            }
        }
    }

    private func binding(for input: BlocksBlock.CalculatorInput) -> Binding<Double> {
        Binding(
            get: { values[input.id] ?? input.value },
            set: { values[input.id] = $0 }
        )
    }

    private func outputText(_ output: BlocksBlock.CalculatorOutput) -> String {
        switch BlocksFormula.evaluate(output.formula, values: scope) {
        case .success(let value):
            return BlocksFormat.display(value) + (output.unit.map { " " + $0 } ?? "")
        case .failure:
            return "—"
        }
    }

    /// The chart is sampled here and drawn by the ordinary chart view: one chart renderer, so a
    /// calculator's curve and a bot's chart cannot look like two different apps.
    private var chartBlock: BlocksBlock.Chart? {
        guard let spec = calculator.chart, !spec.series.isEmpty else { return nil }
        let low = BlocksFormula.value(spec.from, values: scope) ?? 0
        let high = BlocksFormula.value(spec.to, values: scope) ?? low
        let step = Swift.max(0.0001, spec.step)
        guard high > low else { return nil }

        let count = Swift.min(60, Swift.max(2, Int(((high - low) / step).rounded()) + 1))
        var labels: [String] = []
        var series: [BlocksBlock.ChartSeries] = []

        for index in 0..<count {
            let x = low + Double(index) * step
            labels.append(BlocksFormat.display(x))
        }

        for line in spec.series {
            var data: [Double?] = []
            for index in 0..<count {
                let x = low + Double(index) * step
                data.append(BlocksFormula.value(line.formula, values: scope, named: spec.xName, at: x))
            }
            series.append(BlocksBlock.ChartSeries(name: line.name, data: data))
        }

        return BlocksBlock.Chart(kind: BlocksBlock.ChartKind(wire: spec.kind),
                                 title: spec.title,
                                 x: labels,
                                 series: series,
                                 unit: spec.unit,
                                 tone: nil,
                                 source: nil)
    }
}

// MARK: - Simulate

/// A formula played over time.
///
/// There is no timer: the card draws the state at `t`, and a slider moves `t`. A card that animates
/// itself in a transcript is a card that keeps redrawing while the owner reads something else, and
/// the numbers are the point — the motion is a way of asking "and at year 12?".
struct BlocksSimulateView: View {
    let simulate: BlocksBlock.Simulate
    let theme: CardTheme

    @State private var values: [String: Double] = [:]
    @State private var at: Double = 0

    init(simulate: BlocksBlock.Simulate, theme: CardTheme) {
        self.simulate = simulate
        self.theme = theme
        var initial = simulate.values
        for input in simulate.inputs { initial[input.id] = input.value }
        _values = State(initialValue: initial)
        _at = State(initialValue: simulate.tTo)
    }

    private var scope: [String: Double] {
        var scope = values
        for input in simulate.inputs { scope[input.id] = values[input.id] ?? input.value }
        return scope
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if let title = simulate.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            ForEach(Array(simulate.inputs.prefix(4).enumerated()), id: \.offset) { _, input in
                HStack(spacing: 7) {
                    Text(verbatim: input.label)
                        .font(.system(size: 10.5))
                        .foregroundStyle(theme.ink)
                        .lineLimit(1)
                        .frame(width: 78, alignment: .leading)

                    Slider(value: Binding(get: { values[input.id] ?? input.value },
                                          set: { values[input.id] = $0 }),
                           in: input.min...Swift.max(input.max, input.min + 0.0001),
                           step: Swift.max(0.0001, input.step))
                        .tint(theme.accent)
                        .accessibilityLabel(Text(verbatim: input.label))

                    Text(verbatim: BlocksFormat.display(values[input.id] ?? input.value)
                         + (input.unit.map { " " + $0 } ?? ""))
                        .font(.system(size: 10))
                        .monospacedDigit()
                        .foregroundStyle(theme.mutedInk)
                        .frame(width: 52, alignment: .trailing)
                }
            }

            HStack(spacing: 7) {
                Text(verbatim: simulate.tName)
                    .font(.system(size: 10.5, weight: .medium))
                    .foregroundStyle(theme.ink)
                    .frame(width: 78, alignment: .leading)

                Slider(value: $at,
                       in: 0...Swift.max(0.0001, simulate.tTo),
                       step: Swift.max(0.0001, simulate.tStep))
                    .tint(theme.accent)
                    .accessibilityLabel(Text(verbatim: simulate.tName))

                Text(verbatim: BlocksFormat.display(at) + (simulate.tUnit.map { " " + $0 } ?? ""))
                    .font(.system(size: 10))
                    .monospacedDigit()
                    .foregroundStyle(theme.mutedInk)
                    .frame(width: 52, alignment: .trailing)
            }

            if simulate.view.drawsDots {
                dots
            } else {
                curve
            }

            if let source = simulate.source {
                Text(verbatim: source)
                    .font(.system(size: 9.5))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }

    private var dots: some View {
        VStack(alignment: .leading, spacing: 6) {
            ForEach(Array(simulate.view.piles.prefix(3).enumerated()), id: \.offset) { index, pile in
                let value = BlocksFormula.value(pile.formula,
                                                values: scope,
                                                named: simulate.tName,
                                                at: at) ?? 0
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text(verbatim: pile.name)
                            .font(.system(size: 10.5, weight: .medium))
                            .foregroundStyle(theme.ink)
                            .lineLimit(1)

                        Spacer(minLength: 0)

                        Text(verbatim: BlocksFormat.display(value) + (simulate.unit.map { " " + $0 } ?? ""))
                            .font(.system(size: 10.5, weight: .semibold))
                            .monospacedDigit()
                            .foregroundStyle(BlocksPalette.colour(index, theme))
                    }

                    dotsGrid(value: value, tint: BlocksPalette.colour(index, theme))
                }
            }

            if let per = simulate.view.per, per > 0 {
                Text(verbatim: "Each dot is \(BlocksFormat.display(per))"
                     + (simulate.unit.map { " " + $0 } ?? ""))
                    .font(.system(size: 9))
                    .foregroundStyle(theme.mutedInk)
            }
        }
    }

    /// The dots, capped: past a few hundred the picture stops being a count and starts being a
    /// rectangle, and the number beside it is the exact answer anyway.
    private func dotsGrid(value: Double, tint: Color) -> some View {
        let per = simulate.view.per ?? 1
        let count = per > 0 ? Int(Swift.min(240, Swift.max(0, value / per))) : 0

        return LazyVGrid(columns: [GridItem(.adaptive(minimum: 6, maximum: 8), spacing: 2)],
                         alignment: .leading,
                         spacing: 2) {
            ForEach(0..<count, id: \.self) { _ in
                Circle()
                    .fill(tint)
                    .frame(width: 5, height: 5)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityHidden(true)
    }

    /// `kind: "chart"`: the whole run at once, as a line — the same chart view the `chart` block uses.
    private var curve: some View {
        let step = Swift.max(0.0001, simulate.tStep)
        let count = Swift.min(60, Swift.max(2, Int((simulate.tTo / step).rounded()) + 1))
        var labels: [String] = []
        var series: [BlocksBlock.ChartSeries] = []

        for index in 0..<count {
            labels.append(BlocksFormat.display(Double(index) * step))
        }
        for pile in simulate.view.piles.prefix(3) {
            var data: [Double?] = []
            for index in 0..<count {
                let t = Double(index) * step
                data.append(BlocksFormula.value(pile.formula,
                                                values: scope,
                                                named: simulate.tName,
                                                at: t))
            }
            series.append(BlocksBlock.ChartSeries(name: pile.name, data: data))
        }

        return BlocksChartView(chart: BlocksBlock.Chart(kind: .line,
                                                        title: nil,
                                                        x: labels,
                                                        series: series,
                                                        unit: simulate.unit,
                                                        tone: nil,
                                                        source: nil),
                               theme: theme)
    }
}

// MARK: - A field's own value, as a number where it has one

extension BlocksBlock.FormValue {
    /// The value as a slider's number. A field written as text but drawn as a slider is a bot's
    /// mistake; the slider starts at its minimum rather than at a string.
    var numberValue: Double? {
        if case .number(let value) = self { return value }
        if case .text(let text) = self { return Double(text) }
        return nil
    }
}
