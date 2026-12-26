import Foundation

/// The `blocks` card kind: one answer, drawn as a list of blocks.
///
/// A bot writes `{"kind":"blocks","blocks":[…]}` (see `docs/BLOCKS.md`) and every surface draws the
/// same document with its own widgets. This file is the *document*: every type and every field in
/// that spec, decoded the way `CardModel` decodes a card — forgiving, never throwing, never dropping
/// a block it did not expect.
///
/// Two rules come straight from the spec and are worth stating in the code that implements them:
///
/// * **a type this build does not know is still drawn.** It becomes `.unknown(type:raw:)`, carrying
///   its own JSON, and the renderer draws a readable line from it. Dropping it would leave a hole in
///   the answer; crashing would lose the rest of it.
/// * **no block invents data.** Every number here came from the document; a field that is absent,
///   null or the wrong shape is absent, and each view has a shape for that.

// MARK: - JSON

/// One JSON value, decoded without knowing a schema.
///
/// A block list is 36 types with a dozen shapes of nested thing; naming a `Raw…` struct per shape
/// would be a second copy of the spec that drifts the first time a field is added. One value type
/// plus the reader below reads any document, and an unknown field on a known block is ignored for
/// free — which is the spec's rule.
public enum BlocksJSON: Sendable, Equatable {
    case null
    case bool(Bool)
    case number(Double)
    case string(String)
    case array([BlocksJSON])
    case object([String: BlocksJSON])

    public var string: String? {
        if case .string(let value) = self { return value }
        return nil
    }

    /// A finite number, or nothing. `NaN` and the infinities are not numbers a block may carry: the
    /// host refuses them, and a chart drawn from one would have no scale.
    public var number: Double? {
        if case .number(let value) = self, value.isFinite { return value }
        return nil
    }

    public var bool: Bool? {
        if case .bool(let value) = self { return value }
        return nil
    }

    public var array: [BlocksJSON]? {
        if case .array(let values) = self { return values }
        return nil
    }

    public var object: [String: BlocksJSON]? {
        if case .object(let fields) = self { return fields }
        return nil
    }

    /// The value as JSON text, for a block this build cannot draw: the raw block is carried, not
    /// thrown away, so a newer surface (or a log) still has what the bot wrote.
    public var compactJSON: String {
        switch self {
        case .null:
            return "null"
        case .bool(let value):
            return value ? "true" : "false"
        case .number(let value):
            return BlocksFormat.number(value)
        case .string(let value):
            return BlocksJSON.quoted(value)
        case .array(let values):
            return "[" + values.map(\.compactJSON).joined(separator: ",") + "]"
        case .object(let fields):
            let body = fields.keys.sorted().map { key in
                BlocksJSON.quoted(key) + ":" + (fields[key]?.compactJSON ?? "null")
            }
            return "{" + body.joined(separator: ",") + "}"
        }
    }

    /// A JSON string literal. Written out rather than reached through a serialiser because the raw
    /// block's text is shown to the owner: a control character must not arrive as one.
    static func quoted(_ value: String) -> String {
        var out = "\""
        for character in value.unicodeScalars {
            switch character.value {
            case 0x22:
                out += "\\\""
            case 0x5C:
                out += "\\\\"
            case 0x0A:
                out += "\\n"
            case 0x0D:
                out += "\\r"
            case 0x09:
                out += "\\t"
            case 0x00..<0x20:
                out += String(format: "\\u%04x", character.value)
            default:
                out.unicodeScalars.append(character)
            }
        }
        return out + "\""
    }
}

extension BlocksJSON: Decodable {
    /// Decoded by trying the shapes in turn. `Bool` first: `JSONDecoder` refuses `1` as a bool, so
    /// the order cannot swallow a number.
    public init(from decoder: Decoder) throws {
        let container = try decoder.singleValueContainer()
        if container.decodeNil() {
            self = .null
        } else if let value = try? container.decode(Bool.self) {
            self = .bool(value)
        } else if let value = try? container.decode(Double.self) {
            self = .number(value)
        } else if let value = try? container.decode(String.self) {
            self = .string(value)
        } else if let value = try? container.decode([BlocksJSON].self) {
            self = .array(value)
        } else if let value = try? container.decode([String: BlocksJSON].self) {
            self = .object(value)
        } else {
            self = .null
        }
    }
}

// MARK: - Formatting

/// The number and text formatting every block shares.
///
/// Deliberately locale-free: a card's numbers are the bot's numbers, and a phone set to a comma
/// decimal separator must not turn `4.5` into `4,5` in a place the bot wrote as a code, or make two
/// surfaces disagree about the same document.
public enum BlocksFormat {
    /// JSON text for a number: an integer stays an integer.
    public static func number(_ value: Double) -> String {
        guard value.isFinite else { return "0" }
        if value == value.rounded(), abs(value) < 1e15 { return String(Int64(value)) }
        return String(value)
    }

    /// What a value draws as: no trailing zeros, two decimals at most.
    public static func display(_ value: Double) -> String {
        guard value.isFinite else { return "—" }
        if value == value.rounded(), abs(value) < 1e15 { return String(Int64(value)) }
        var text = String(format: "%.2f", value)
        while text.hasSuffix("0") { text.removeLast() }
        if text.hasSuffix(".") { text.removeLast() }
        return text
    }

    /// A `change` chip's number: always signed, because the sign is the point.
    public static func change(_ value: Double) -> String {
        let sign = value > 0 ? "+" : (value < 0 ? "" : "±")
        return sign + display(value)
    }

    /// A trimmed, non-empty string: an empty optional is an absent one, everywhere.
    public static func text(_ value: String?) -> String? {
        guard let value else { return nil }
        let trimmed = value.trimmingCharacters(in: .whitespacesAndNewlines)
        return trimmed.isEmpty ? nil : trimmed
    }

    /// A byte count a person reads. A file card shows `46 KB`, never `47104`; a raw count is a
    /// number nobody can size, and the exact bytes are in the link's own headers.
    public static func bytes(_ value: Double?) -> String? {
        guard let value, value.isFinite, value >= 0 else { return nil }
        let units = ["B", "KB", "MB", "GB", "TB"]
        var size = value
        var unit = 0
        while size >= 1024, unit < units.count - 1 {
            size /= 1024
            unit += 1
        }
        if unit == 0 { return "\(Int(size)) B" }
        let decimals = size < 10 ? 1 : 0
        return String(format: "%.\(decimals)f", size) + " " + units[unit]
    }
}

// MARK: - The document

/// A decoded `{"kind":"blocks","blocks":[…]}` answer.
public struct BlocksDocument: Sendable, Equatable {
    public let blocks: [BlocksBlock]

    public init(blocks: [BlocksBlock]) {
        self.blocks = blocks
    }

    /// The whole document, or nil when it is not a block document at all.
    ///
    /// Nil is only for "this is not a blocks answer" — unreadable bytes, or an object with no
    /// `blocks` array. A *block* this build does not know never makes this nil: it becomes
    /// `.unknown`, which the renderer draws.
    public static func decode(_ data: Data) -> BlocksDocument? {
        guard let value = try? JSONDecoder().decode(BlocksJSON.self, from: data) else { return nil }
        return decode(json: value)
    }

    public static func decode(json value: BlocksJSON) -> BlocksDocument? {
        guard let fields = value.object, let raw = fields["blocks"]?.array else { return nil }
        return decode(blocks: raw)
    }

    /// The same, from the array a card's decoder already has in hand.
    public static func decode(blocks raw: [BlocksJSON]) -> BlocksDocument? {
        let blocks = raw.map { BlocksBlock.from($0) }
        guard !blocks.isEmpty else { return nil }
        return BlocksDocument(blocks: blocks)
    }

    /// What the card is called in a log, a VoiceOver label or a collapsed row: the first thing in it
    /// that has a name, else the fact that it is a drawing.
    public var title: String {
        for block in blocks {
            if let title = block.titleText { return title }
        }
        return "Blocks"
    }
}

// MARK: - Blocks

/// One block. One case per type in `docs/BLOCKS.md`, plus `.unknown`.
///
/// `indirect` because containers hold blocks: a `section` of `grid`s of `stat`s is three levels, and
/// the document's own `children`/`tabs` are unbounded.
public indirect enum BlocksBlock: Sendable, Equatable {
    // Containers
    case section(Section)
    case row([BlocksBlock])
    case grid([BlocksBlock])
    case columns([BlocksBlock])
    case tabs([Tab])
    case include(id: String)
    // Data
    case chart(Chart)
    case kpis([KPI])
    case table(Table)
    case list(List)
    case heatmap(Heatmap)
    case progress(Progress)
    case streak(Streak)
    case timeline(Timeline)
    case flow(Flow)
    case steps(Steps)
    case layers(Layers)
    case flip(Flip)
    case checklist(Checklist)
    case form(Form)
    case calculator(Calculator)
    case simulate(Simulate)
    // Talking, and acting
    case callout(Callout)
    case actions([ActionItem])
    case tiles([Tile])
    case images(Images)
    case source(Source)
    /// A file the host holds: a name, a byte count and a signed link (`docs/FILES.md`).
    case file(FileBlock)
    // Atoms
    case heading(String)
    case text(String)
    case stat(Stat)
    case divider
    case badge(Badge)
    case link(Link)
    case button(Button)
    case image(ImageBlock)
    case bar(Bar)
    /// A type this build does not know. `raw` is the block exactly as the document wrote it.
    case unknown(type: String, raw: String)
}

// MARK: - The blocks

public extension BlocksBlock {

    struct Section: Sendable, Equatable {
        public let title: String?
        public let collapsed: Bool
        public let children: [BlocksBlock]

        public init(title: String? = nil, collapsed: Bool = false, children: [BlocksBlock] = []) {
            self.title = title
            self.collapsed = collapsed
            self.children = children
        }
    }

    struct Tab: Sendable, Equatable {
        public let label: String
        public let children: [BlocksBlock]

        public init(label: String, children: [BlocksBlock] = []) {
            self.label = label
            self.children = children
        }
    }

    /// The eight charts, named as the spec names them. An unknown `kind` draws a line: a chart whose
    /// shape this build does not know still shows the numbers rather than nothing.
    public enum ChartKind: String, Sendable, Equatable, CaseIterable {
        case line, bar, hbar, donut, pie, stacked, area, combo

        public init(wire: String?) {
            self = ChartKind(rawValue: (wire ?? "").lowercased()) ?? .line
        }
    }

    struct ChartSeries: Sendable, Equatable {
        public let name: String?
        /// `null` is a gap and is kept: a line with a hole in it is the truth, a line drawn across
        /// the missing month is not.
        public let data: [Double?]

        public init(name: String? = nil, data: [Double?] = []) {
            self.name = name
            self.data = data
        }
    }

    struct Chart: Sendable, Equatable {
        public let kind: ChartKind
        public let title: String?
        public let x: [String]
        public let series: [ChartSeries]
        public let unit: String?
        /// `change` colours a single line by gain or loss.
        public let tone: String?
        public let source: String?

        public init(kind: ChartKind = .line,
                    title: String? = nil,
                    x: [String] = [],
                    series: [ChartSeries] = [],
                    unit: String? = nil,
                    tone: String? = nil,
                    source: String? = nil) {
            self.kind = kind
            self.title = title
            self.x = x
            self.series = series
            self.unit = unit
            self.tone = tone
            self.source = source
        }
    }

    struct KPI: Sendable, Equatable {
        public let label: String
        /// Held as text: the spec's value is a number, but a bot that writes "1.2 M" has still
        /// written something true, and the KPI draws it rather than refusing the block.
        public let value: String
        public let unit: String?
        public let change: Double?
        public let changeUnit: String?
        public let trend: [Double]

        public init(label: String,
                    value: String,
                    unit: String? = nil,
                    change: Double? = nil,
                    changeUnit: String? = nil,
                    trend: [Double] = []) {
            self.label = label
            self.value = value
            self.unit = unit
            self.change = change
            self.changeUnit = changeUnit
            self.trend = trend
        }
    }

    struct Table: Sendable, Equatable {
        public let columns: [String]
        public let rows: [[String]]
        public let caption: String?
        public let highlightRow: Int?
        public let highlightColumn: Int?

        public init(columns: [String] = [],
                    rows: [[String]] = [],
                    caption: String? = nil,
                    highlightRow: Int? = nil,
                    highlightColumn: Int? = nil) {
            self.columns = columns
            self.rows = rows
            self.caption = caption
            self.highlightRow = highlightRow
            self.highlightColumn = highlightColumn
        }
    }

    struct List: Sendable, Equatable {
        public let title: String?
        public let ranked: Bool
        public let items: [ListItem]

        public init(title: String? = nil, ranked: Bool = false, items: [ListItem] = []) {
            self.title = title
            self.ranked = ranked
            self.items = items
        }
    }

    struct ListItem: Sendable, Equatable {
        public let title: String
        public let subtitle: String?
        public let value: String?
        public let icon: String?
        public let image: URL?
        public let run: String?
        public let url: URL?

        public init(title: String,
                    subtitle: String? = nil,
                    value: String? = nil,
                    icon: String? = nil,
                    image: URL? = nil,
                    run: String? = nil,
                    url: URL? = nil) {
            self.title = title
            self.subtitle = subtitle
            self.value = value
            self.icon = icon
            self.image = image
            self.run = run
            self.url = url
        }
    }

    struct Heatmap: Sendable, Equatable {
        public let title: String?
        public let rows: [String]
        public let cols: [String]
        public let values: [[Double?]]
        public let unit: String?
        public let scale: String?

        public var diverging: Bool { (scale ?? "").lowercased() == "diverging" }

        public init(title: String? = nil,
                    rows: [String] = [],
                    cols: [String] = [],
                    values: [[Double?]] = [],
                    unit: String? = nil,
                    scale: String? = nil) {
            self.title = title
            self.rows = rows
            self.cols = cols
            self.values = values
            self.unit = unit
            self.scale = scale
        }
    }

    struct Progress: Sendable, Equatable {
        public let title: String?
        public let value: Double
        public let goal: Double
        public let unit: String?
        public let steps: [ProgressStep]

        public init(title: String? = nil,
                    value: Double = 0,
                    goal: Double = 1,
                    unit: String? = nil,
                    steps: [ProgressStep] = []) {
            self.title = title
            self.value = value
            self.goal = goal
            self.unit = unit
            self.steps = steps
        }
    }

    struct ProgressStep: Sendable, Equatable {
        public let label: String
        public let at: Double

        public init(label: String, at: Double) {
            self.label = label
            self.at = at
        }
    }

    struct Streak: Sendable, Equatable {
        public let count: Int
        public let label: String?
        public let unit: String?
        public let days: [StreakDay]

        public init(count: Int = 0, label: String? = nil, unit: String? = nil, days: [StreakDay] = []) {
            self.count = count
            self.label = label
            self.unit = unit
            self.days = days
        }
    }

    struct StreakDay: Sendable, Equatable {
        public let label: String
        public let date: String?
        public let done: Bool
        public let today: Bool

        public init(label: String, date: String? = nil, done: Bool = false, today: Bool = false) {
            self.label = label
            self.date = date
            self.done = done
            self.today = today
        }
    }

    struct Timeline: Sendable, Equatable {
        public let title: String?
        public let groups: [TimelineGroup]

        public init(title: String? = nil, groups: [TimelineGroup] = []) {
            self.title = title
            self.groups = groups
        }
    }

    struct TimelineGroup: Sendable, Equatable {
        public let label: String
        public let items: [TimelineItem]

        public init(label: String, items: [TimelineItem] = []) {
            self.label = label
            self.items = items
        }
    }

    struct TimelineItem: Sendable, Equatable {
        public let time: String?
        public let title: String
        public let place: String?
        public let note: String?
        public let icon: String?

        public init(time: String? = nil,
                    title: String,
                    place: String? = nil,
                    note: String? = nil,
                    icon: String? = nil) {
            self.time = time
            self.title = title
            self.place = place
            self.note = note
            self.icon = icon
        }
    }

    struct Flow: Sendable, Equatable {
        public let id: String?
        public let title: String?
        public let direction: String?
        public let nodes: [FlowNode]
        public let groups: [FlowGroup]

        public init(id: String? = nil,
                    title: String? = nil,
                    direction: String? = nil,
                    nodes: [FlowNode] = [],
                    groups: [FlowGroup] = []) {
            self.id = id
            self.title = title
            self.direction = direction
            self.nodes = nodes
            self.groups = groups
        }
    }

    struct FlowNode: Sendable, Equatable {
        public let id: String
        public let label: String
        public let icon: String?
        public let note: String?
        public let holds: [String]

        public init(id: String, label: String, icon: String? = nil, note: String? = nil, holds: [String] = []) {
            self.id = id
            self.label = label
            self.icon = icon
            self.note = note
            self.holds = holds
        }
    }

    struct FlowGroup: Sendable, Equatable {
        public let label: String
        public let nodes: [String]
        public let count: Int?

        public init(label: String, nodes: [String] = [], count: Int? = nil) {
            self.label = label
            self.nodes = nodes
            self.count = count
        }
    }

    struct Steps: Sendable, Equatable {
        public let title: String?
        public let flowID: String?
        public let items: [StepItem]

        public init(title: String? = nil, flowID: String? = nil, items: [StepItem] = []) {
            self.title = title
            self.flowID = flowID
            self.items = items
        }
    }

    struct StepItem: Sendable, Equatable {
        public let title: String
        public let text: String?
        public let node: String?
        public let image: URL?
        public let holds: [String]
        public let send: Bool
        public let tick: Int?

        public init(title: String,
                    text: String? = nil,
                    node: String? = nil,
                    image: URL? = nil,
                    holds: [String] = [],
                    send: Bool = false,
                    tick: Int? = nil) {
            self.title = title
            self.text = text
            self.node = node
            self.image = image
            self.holds = holds
            self.send = send
            self.tick = tick
        }
    }

    struct Layers: Sendable, Equatable {
        public let title: String?
        public let caption: String?
        public let layers: [LayerItem]

        public init(title: String? = nil, caption: String? = nil, layers: [LayerItem] = []) {
            self.title = title
            self.caption = caption
            self.layers = layers
        }
    }

    struct LayerItem: Sendable, Equatable {
        public let id: String?
        public let label: String
        public let tone: String?
        public let note: String?

        public init(id: String? = nil, label: String, tone: String? = nil, note: String? = nil) {
            self.id = id
            self.label = label
            self.tone = tone
            self.note = note
        }
    }

    struct Flip: Sendable, Equatable {
        public let title: String?
        public let cards: [FlipCard]

        public init(title: String? = nil, cards: [FlipCard] = []) {
            self.title = title
            self.cards = cards
        }
    }

    struct FlipCard: Sendable, Equatable {
        public let front: String
        public let back: String
        public let image: URL?

        public init(front: String, back: String, image: URL? = nil) {
            self.front = front
            self.back = back
            self.image = image
        }
    }

    struct Checklist: Sendable, Equatable {
        public let title: String?
        public let numbered: Bool
        public let items: [ChecklistItem]

        public init(title: String? = nil, numbered: Bool = false, items: [ChecklistItem] = []) {
            self.title = title
            self.numbered = numbered
            self.items = items
        }
    }

    struct ChecklistItem: Sendable, Equatable {
        public let text: String
        public let group: String?

        public init(text: String, group: String? = nil) {
            self.text = text
            self.group = group
        }
    }

    struct Form: Sendable, Equatable {
        public let id: String?
        public let title: String?
        public let fields: [FormField]

        public init(id: String? = nil, title: String? = nil, fields: [FormField] = []) {
            self.id = id
            self.title = title
            self.fields = fields
        }
    }

    /// A form field's kind. `text` is the fallback: a kind this build does not know is still a
    /// question with an answer, not a field silently dropped.
    public enum FormFieldKind: String, Sendable, Equatable, CaseIterable {
        case select, radio, checkbox, slider, text

        public init(wire: String?) {
            self = FormFieldKind(rawValue: (wire ?? "").lowercased()) ?? .text
        }
    }

    /// One field's initial value, as the document wrote it.
    public enum FormValue: Sendable, Equatable {
        case text(String)
        case number(Double)
        case flag(Bool)

        public var text: String {
            switch self {
            case .text(let value): return value
            case .number(let value): return BlocksFormat.display(value)
            case .flag(let value): return value ? "yes" : "no"
            }
        }
    }

    struct FormOption: Sendable, Equatable {
        public let value: String
        public let label: String
        public let note: String?

        public init(value: String, label: String, note: String? = nil) {
            self.value = value
            self.label = label
            self.note = note
        }
    }

    struct FormField: Sendable, Equatable {
        public let id: String
        public let kind: FormFieldKind
        public let label: String
        public let value: FormValue?
        public let required: Bool
        public let group: String?
        public let options: [FormOption]
        public let min: Double?
        public let max: Double?
        public let step: Double?
        public let unit: String?
        public let placeholder: String?
        public let multiline: Bool

        public init(id: String,
                    kind: FormFieldKind = .text,
                    label: String,
                    value: FormValue? = nil,
                    required: Bool = false,
                    group: String? = nil,
                    options: [FormOption] = [],
                    min: Double? = nil,
                    max: Double? = nil,
                    step: Double? = nil,
                    unit: String? = nil,
                    placeholder: String? = nil,
                    multiline: Bool = false) {
            self.id = id
            self.kind = kind
            self.label = label
            self.value = value
            self.required = required
            self.group = group
            self.options = options
            self.min = min
            self.max = max
            self.step = step
            self.unit = unit
            self.placeholder = placeholder
            self.multiline = multiline
        }
    }

    struct Calculator: Sendable, Equatable {
        public let inputs: [CalculatorInput]
        public let outputs: [CalculatorOutput]
        public let chart: CalculatorChart?

        public init(inputs: [CalculatorInput] = [],
                    outputs: [CalculatorOutput] = [],
                    chart: CalculatorChart? = nil) {
            self.inputs = inputs
            self.outputs = outputs
            self.chart = chart
        }
    }

    struct CalculatorInput: Sendable, Equatable {
        public let id: String
        public let label: String
        public let min: Double
        public let max: Double
        public let step: Double
        public let value: Double
        public let unit: String?

        public init(id: String,
                    label: String,
                    min: Double = 0,
                    max: Double = 100,
                    step: Double = 1,
                    value: Double = 0,
                    unit: String? = nil) {
            self.id = id
            self.label = label
            self.min = min
            self.max = max
            self.step = step
            self.value = value
            self.unit = unit
        }
    }

    struct CalculatorOutput: Sendable, Equatable {
        public let label: String
        public let formula: String
        public let unit: String?

        public init(label: String, formula: String, unit: String? = nil) {
            self.label = label
            self.formula = formula
            self.unit = unit
        }
    }

    struct CalculatorChart: Sendable, Equatable {
        public let kind: String?
        public let title: String?
        public let unit: String?
        /// The x axis is a range, and both ends may be a formula — the spec says "numbers or
        /// formulas" — so they are kept as expressions and evaluated with the inputs.
        public let xName: String
        public let from: String
        public let to: String
        public let step: Double
        public let series: [CalculatorSeries]

        public init(kind: String? = nil,
                    title: String? = nil,
                    unit: String? = nil,
                    xName: String = "x",
                    from: String = "0",
                    to: String = "10",
                    step: Double = 1,
                    series: [CalculatorSeries] = []) {
            self.kind = kind
            self.title = title
            self.unit = unit
            self.xName = xName
            self.from = from
            self.to = to
            self.step = step
            self.series = series
        }
    }

    struct CalculatorSeries: Sendable, Equatable {
        public let name: String
        public let formula: String

        public init(name: String, formula: String) {
            self.name = name
            self.formula = formula
        }
    }

    struct Simulate: Sendable, Equatable {
        public let title: String?
        public let tName: String
        public let tTo: Double
        public let tStep: Double
        public let tUnit: String?
        public let speed: Double?
        public let inputs: [CalculatorInput]
        public let values: [String: Double]
        public let view: SimulateView
        public let unit: String?
        public let source: String?

        public init(title: String? = nil,
                    tName: String = "t",
                    tTo: Double = 10,
                    tStep: Double = 1,
                    tUnit: String? = nil,
                    speed: Double? = nil,
                    inputs: [CalculatorInput] = [],
                    values: [String: Double] = [:],
                    view: SimulateView = SimulateView(),
                    unit: String? = nil,
                    source: String? = nil) {
            self.title = title
            self.tName = tName
            self.tTo = tTo
            self.tStep = tStep
            self.tUnit = tUnit
            self.speed = speed
            self.inputs = inputs
            self.values = values
            self.view = view
            self.unit = unit
            self.source = source
        }
    }

    struct SimulateView: Sendable, Equatable {
        public let kind: String?
        /// The amount one dot stands for.
        public let per: Double?
        public let start: Double?
        public let piles: [SimulatePile]

        public var drawsDots: Bool { (kind ?? "").lowercased() != "chart" }

        public init(kind: String? = nil, per: Double? = nil, start: Double? = nil, piles: [SimulatePile] = []) {
            self.kind = kind
            self.per = per
            self.start = start
            self.piles = piles
        }
    }

    struct SimulatePile: Sendable, Equatable {
        public let name: String
        public let formula: String
        public let adds: String?

        public init(name: String, formula: String, adds: String? = nil) {
            self.name = name
            self.formula = formula
            self.adds = adds
        }
    }

    struct Callout: Sendable, Equatable {
        public let tone: String?
        public let title: String?
        public let text: String

        public init(tone: String? = nil, title: String? = nil, text: String) {
            self.tone = tone
            self.title = title
            self.text = text
        }
    }

    struct ActionItem: Sendable, Equatable {
        public let label: String
        public let run: String

        public init(label: String, run: String) {
            self.label = label
            self.run = run
        }
    }

    struct Tile: Sendable, Equatable {
        public let title: String
        public let subtitle: String?
        public let image: URL?
        public let icon: String?
        /// `ask` names a message the card would like put in the composer; this surface has no
        /// composer-fill channel from a card, so it travels as the same message `run` does.
        public let ask: String?
        public let run: String?

        public init(title: String,
                    subtitle: String? = nil,
                    image: URL? = nil,
                    icon: String? = nil,
                    ask: String? = nil,
                    run: String? = nil) {
            self.title = title
            self.subtitle = subtitle
            self.image = image
            self.icon = icon
            self.ask = ask
            self.run = run
        }
    }

    struct Images: Sendable, Equatable {
        public let title: String?
        public let images: [ImageItem]

        public init(title: String? = nil, images: [ImageItem] = []) {
            self.title = title
            self.images = images
        }
    }

    struct ImageItem: Sendable, Equatable {
        public let url: URL
        public let caption: String?
        public let source: String?

        public init(url: URL, caption: String? = nil, source: String? = nil) {
            self.url = url
            self.caption = caption
            self.source = source
        }
    }

    struct Source: Sendable, Equatable {
        public let text: String
        public let url: URL?

        public init(text: String, url: URL? = nil) {
            self.text = text
            self.url = url
        }
    }

    struct Stat: Sendable, Equatable {
        public let label: String
        public let value: String
        public let unit: String?
        public let change: Double?
        public let changeUnit: String?

        public init(label: String, value: String, unit: String? = nil,
                    change: Double? = nil, changeUnit: String? = nil) {
            self.label = label
            self.value = value
            self.unit = unit
            self.change = change
            self.changeUnit = changeUnit
        }
    }

    struct Badge: Sendable, Equatable {
        public let text: String
        public let tone: String?

        public init(text: String, tone: String? = nil) {
            self.text = text
            self.tone = tone
        }
    }

    struct Link: Sendable, Equatable {
        public let text: String
        public let url: URL

        public init(text: String, url: URL) {
            self.text = text
            self.url = url
        }
    }

    struct Button: Sendable, Equatable {
        public let label: String
        public let run: String?
        public let url: URL?

        public init(label: String, run: String? = nil, url: URL? = nil) {
            self.label = label
            self.run = run
            self.url = url
        }
    }

    struct ImageBlock: Sendable, Equatable {
        public let url: URL?
        public let caption: String?

        public init(url: URL? = nil, caption: String? = nil) {
            self.url = url
            self.caption = caption
        }
    }

    struct Bar: Sendable, Equatable {
        public let label: String
        public let value: Double
        public let max: Double?
        public let unit: String?

        public init(label: String, value: Double, max: Double? = nil, unit: String? = nil) {
            self.label = label
            self.value = value
            self.max = max
            self.unit = unit
        }
    }

    /// One file the host holds, as a card. `url` is the signed link the host answered — the card
    /// never builds one and never fetches the bytes; opening the link is the download.
    struct FileBlock: Sendable, Equatable {
        public let name: String
        public let url: URL
        public let size: Double?
        public let mime: String?
        public let title: String?

        public init(name: String, url: URL, size: Double? = nil, mime: String? = nil, title: String? = nil) {
            self.name = name
            self.url = url
            self.size = size
            self.mime = mime
            self.title = title
        }

        /// The byte count a person reads: `512 B`, `46 KB`, `2.4 MB`.
        public var sizeText: String? { BlocksFormat.bytes(size) }
    }
}

// MARK: - Naming, for the surfaces that need a line of text

public extension BlocksBlock {
    /// The spec's name for this block — the string in `docs/BLOCKS.md`'s `type` column. Used by the
    /// guards, by the fallback's own line, and by anything that has to say what it could not draw.
    var typeName: String {
        switch self {
        case .section: return "section"
        case .row: return "row"
        case .grid: return "grid"
        case .columns: return "columns"
        case .tabs: return "tabs"
        case .include: return "include"
        case .chart: return "chart"
        case .kpis: return "kpis"
        case .table: return "table"
        case .list: return "list"
        case .heatmap: return "heatmap"
        case .progress: return "progress"
        case .streak: return "streak"
        case .timeline: return "timeline"
        case .flow: return "flow"
        case .steps: return "steps"
        case .layers: return "layers"
        case .flip: return "flip"
        case .checklist: return "checklist"
        case .form: return "form"
        case .calculator: return "calculator"
        case .simulate: return "simulate"
        case .callout: return "callout"
        case .actions: return "actions"
        case .tiles: return "tiles"
        case .images: return "images"
        case .source: return "source"
        case .file: return "file"
        case .heading: return "heading"
        case .text: return "text"
        case .stat: return "stat"
        case .divider: return "divider"
        case .badge: return "badge"
        case .link: return "link"
        case .button: return "button"
        case .image: return "image"
        case .bar: return "bar"
        case .unknown(let type, _): return type.isEmpty ? "unknown" : type
        }
    }

    /// The first name this block carries, if it has one — what a collapsed section, a card title or a
    /// fallback's first line reads.
    var titleText: String? {
        switch self {
        case .section(let value): return value.title
        case .chart(let value): return value.title
        case .list(let value): return value.title
        case .heatmap(let value): return value.title
        case .progress(let value): return value.title
        case .streak(let value): return BlocksFormat.text(value.label)
        case .timeline(let value): return value.title
        case .flow(let value): return value.title
        case .steps(let value): return value.title
        case .layers(let value): return value.title
        case .flip(let value): return value.title
        case .checklist(let value): return value.title
        case .form(let value): return value.title
        case .simulate(let value): return value.title
        case .callout(let value): return value.title
        case .images(let value): return value.title
        case .file(let value): return value.title ?? value.name
        case .heading(let text): return text
        case .text(let text): return text
        case .stat(let value): return value.label
        case .badge(let value): return value.text
        case .link(let value): return value.text
        case .button(let value): return value.label
        case .bar(let value): return value.label
        case .kpis(let items): return items.first?.label
        case .table(let value): return value.caption ?? value.columns.first
        case .tiles(let tiles): return tiles.first?.title
        case .actions(let items): return items.first?.label
        case .source(let value): return value.text
        case .image(let value): return value.caption
        case .include(let id): return "Board \(id)"
        case .row, .grid, .columns, .tabs, .calculator, .divider, .unknown:
            return nil
        }
    }

    /// What a block draws as when this build cannot draw it: its own name if it has one, else the
    /// first text field the document gave, and only then the raw JSON.
    ///
    /// A fallback is never an empty space, so this always returns something for `.unknown`.
    var fallbackSummary: String {
        guard case .unknown(let type, let raw) = self else {
            return titleText ?? typeName
        }
        if let fields = (try? JSONDecoder().decode(BlocksJSON.self, from: Data(raw.utf8)))?.object {
            for key in ["title", "text", "label", "caption", "front", "summary", "name"] {
                if let text = BlocksFormat.text(fields[key]?.string) { return text }
            }
        }
        let name = type.isEmpty ? "block" : "`\(type)` block"
        return "A \(name) this version of Dunebot cannot draw: \(BlocksFormat.clip(raw, to: 240))"
    }
}

public extension BlocksFormat {
    /// One line, cut at a word where it can be, for text that has to fit.
    static func clip(_ text: String, to limit: Int) -> String {
        let flat = text.replacingOccurrences(of: "\n", with: " ")
            .trimmingCharacters(in: .whitespacesAndNewlines)
        guard flat.count > limit else { return flat }
        let cut = flat.prefix(limit)
        if let space = cut.lastIndex(of: " ") {
            return String(cut[cut.startIndex..<space]) + "…"
        }
        return String(cut) + "…"
    }
}

// MARK: - Reading

/// Field access with the spec's leniency: a trimmed non-empty string, a finite number, a bool, an
/// array of things, an http(s) URL. Everything absent stays absent; nothing here throws.
struct BlocksReader {
    let fields: [String: BlocksJSON]

    init(_ fields: [String: BlocksJSON]) {
        self.fields = fields
    }

    init?(_ value: BlocksJSON) {
        guard let fields = value.object else { return nil }
        self.fields = fields
    }

    func raw(_ key: String) -> BlocksJSON? { fields[key] }

    func string(_ key: String) -> String? { BlocksFormat.text(fields[key]?.string) }

    func number(_ key: String) -> Double? { fields[key]?.number }

    func int(_ key: String) -> Int? {
        guard let value = number(key) else { return nil }
        return Int(value.rounded())
    }

    func bool(_ key: String) -> Bool? { fields[key]?.bool }

    func array(_ key: String) -> [BlocksJSON] { fields[key]?.array ?? [] }

    func object(_ key: String) -> BlocksReader? {
        guard let value = fields[key] else { return nil }
        return BlocksReader(value)
    }

    /// A string list: labels, ids, chips. A non-string entry is skipped rather than nulled.
    func strings(_ key: String) -> [String] {
        array(key).compactMap { BlocksFormat.text($0.string) }
    }

    /// A number list. `null` is kept as `nil` — a gap in a series is data.
    func numbers(_ key: String) -> [Double?] {
        array(key).map { $0.number }
    }

    /// The same as `numbers`, without the gaps: a trend line has nothing to draw at a gap.
    func solidNumbers(_ key: String) -> [Double] {
        array(key).compactMap { $0.number }
    }

    /// A picture or a link the card may draw. One gate for every URL in every block: http(s), with a
    /// host, no userinfo, inside the card's own ceiling. `URL(string:)` happily returns
    /// `javascript:` and `https://trusted.example@evil.example/`, so no view is handed either.
    func url(_ key: String) -> URL? {
        guard let text = string(key), text.count <= 2048,
              let url = URL(string: text),
              let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
              let host = url.host, !host.isEmpty,
              url.user == nil, url.password == nil else { return nil }
        return url
    }

    /// Nested blocks: `children`, `tabs[…].children`, `items`. A child that is not an object becomes
    /// `.unknown` like any other, so one malformed child cannot empty its container.
    func blocks(_ key: String) -> [BlocksBlock] {
        array(key).map { BlocksBlock.from($0) }
    }

    func objects(_ key: String) -> [BlocksReader] {
        array(key).compactMap { BlocksReader($0) }
    }
}

// MARK: - Deciding what a block is

public extension BlocksBlock {
    /// One block from its JSON. Never throws, and never returns nil: a value that is not an object of
    /// a type this build knows is `.unknown`, which still draws.
    static func from(_ value: BlocksJSON) -> BlocksBlock {
        guard let reader = BlocksReader(value) else {
            return .unknown(type: rawTypeName(value), raw: value.compactJSON)
        }
        let type = (reader.string("type") ?? "").lowercased()
        switch type {
        case "section":
            return .section(Section(title: reader.string("title"),
                                    collapsed: reader.bool("collapsed") ?? false,
                                    children: reader.blocks("children")))

        case "row":
            return .row(reader.blocks("children"))

        case "grid":
            return .grid(reader.blocks("children"))

        case "columns":
            return .columns(reader.blocks("children"))

        case "tabs":
            let tabs = reader.objects("tabs").compactMap { tab -> Tab? in
                guard let label = tab.string("label") else { return nil }
                return Tab(label: label, children: tab.blocks("children"))
            }
            return .tabs(tabs)

        case "include":
            return .include(id: reader.string("id") ?? "")

        case "chart":
            let series = reader.objects("series").map { entry in
                ChartSeries(name: entry.string("name"), data: entry.numbers("data"))
            }
            return .chart(Chart(kind: ChartKind(wire: reader.string("kind")),
                                title: reader.string("title"),
                                x: reader.strings("x"),
                                series: series,
                                unit: reader.string("unit"),
                                tone: reader.string("tone"),
                                source: reader.string("source")))

        case "kpis":
            let items = reader.objects("items").compactMap { entry -> KPI? in
                guard let label = entry.string("label") else { return nil }
                return KPI(label: label,
                           value: Self.valueText(entry),
                           unit: entry.string("unit"),
                           change: entry.number("change"),
                           changeUnit: entry.string("change_unit"),
                           trend: entry.solidNumbers("trend"))
            }
            return .kpis(items)

        case "table":
            var rows = reader.array("rows").map { row in
                (row.array ?? []).map { $0.string ?? ($0.number.map(BlocksFormat.display) ?? "") }
            }
            let columns = (reader.raw("columns")?.array ?? []).compactMap { $0.string }
            // A row longer than the header is a bot's mistake, not the reader's: the extra cells are
            // dropped rather than shifting every column after them.
            if !columns.isEmpty {
                rows = rows.map { Array($0.prefix(columns.count)) }
            }
            let highlight = reader.object("highlight")
            return .table(Table(columns: columns,
                                rows: rows,
                                caption: reader.string("caption"),
                                highlightRow: highlight?.int("row"),
                                highlightColumn: highlight?.int("column")))

        case "list":
            let items = reader.objects("items").compactMap { entry -> ListItem? in
                guard let title = entry.string("title") else { return nil }
                return ListItem(title: title,
                                subtitle: entry.string("subtitle"),
                                value: Self.valueText(entry),
                                icon: entry.string("icon"),
                                image: entry.url("image"),
                                run: entry.string("run"),
                                url: entry.url("url"))
            }
            return .list(List(title: reader.string("title"),
                              ranked: reader.bool("ranked") ?? false,
                              items: items))

        case "heatmap":
            let values = reader.array("values").map { row in row.array?.map { $0.number } ?? [] }
            return .heatmap(Heatmap(title: reader.string("title"),
                                    rows: reader.strings("rows"),
                                    cols: reader.strings("cols"),
                                    values: values,
                                    unit: reader.string("unit"),
                                    scale: reader.string("scale")))

        case "progress":
            let steps = reader.objects("steps").compactMap { entry -> ProgressStep? in
                guard let label = entry.string("label") else { return nil }
                return ProgressStep(label: label, at: entry.number("at") ?? 0)
            }
            return .progress(Progress(title: reader.string("title"),
                                      value: reader.number("value") ?? 0,
                                      // The spec's `goal` is `> 0`; a document that wrote 0 is drawn
                                      // as a bar with no goal rather than dividing by it.
                                      goal: reader.number("goal") ?? 1,
                                      unit: reader.string("unit"),
                                      steps: steps))

        case "streak":
            let days = reader.objects("days").compactMap { entry -> StreakDay? in
                guard let label = entry.string("label") else { return nil }
                return StreakDay(label: label,
                                 date: entry.string("date"),
                                 done: entry.bool("done") ?? false,
                                 today: entry.bool("today") ?? false)
            }
            return .streak(Streak(count: reader.int("count") ?? 0,
                                  label: reader.string("label"),
                                  unit: reader.string("unit"),
                                  days: days))

        case "timeline":
            let groups = reader.objects("groups").compactMap { group -> TimelineGroup? in
                guard let label = group.string("label") else { return nil }
                let items = group.objects("items").compactMap { entry -> TimelineItem? in
                    guard let title = entry.string("title") else { return nil }
                    return TimelineItem(time: entry.string("time"),
                                        title: title,
                                        place: entry.string("place"),
                                        note: entry.string("note"),
                                        icon: entry.string("icon"))
                }
                return TimelineGroup(label: label, items: items)
            }
            return .timeline(Timeline(title: reader.string("title"), groups: groups))

        case "flow":
            let nodes = reader.objects("nodes").compactMap { entry -> FlowNode? in
                guard let label = entry.string("label") else { return nil }
                return FlowNode(id: entry.string("id") ?? label,
                                label: label,
                                icon: entry.string("icon"),
                                note: entry.string("note"),
                                holds: entry.strings("holds"))
            }
            let groups = reader.objects("groups").compactMap { entry -> FlowGroup? in
                guard let label = entry.string("label") else { return nil }
                return FlowGroup(label: label,
                                 nodes: entry.strings("nodes"),
                                 count: entry.int("count"))
            }
            return .flow(Flow(id: reader.string("id"),
                              title: reader.string("title"),
                              direction: reader.string("direction"),
                              nodes: nodes,
                              groups: groups))

        case "steps":
            let items = reader.objects("items").compactMap { entry -> StepItem? in
                guard let title = entry.string("title") else { return nil }
                return StepItem(title: title,
                                text: entry.string("text"),
                                node: entry.string("node"),
                                image: entry.url("image"),
                                holds: entry.strings("holds"),
                                send: entry.bool("send") ?? false,
                                tick: entry.int("tick"))
            }
            return .steps(Steps(title: reader.string("title"),
                                // `for` is a Swift keyword; the wire field keeps its name.
                                flowID: reader.string("for"),
                                items: items))

        case "layers":
            let layers = reader.objects("layers").compactMap { entry -> LayerItem? in
                guard let label = entry.string("label") else { return nil }
                return LayerItem(id: entry.string("id"),
                                 label: label,
                                 tone: entry.string("tone"),
                                 note: entry.string("note"))
            }
            return .layers(Layers(title: reader.string("title"),
                                  caption: reader.string("caption"),
                                  layers: layers))

        case "flip":
            let cards = reader.objects("cards").compactMap { entry -> FlipCard? in
                guard let front = entry.string("front") else { return nil }
                return FlipCard(front: front,
                                back: entry.string("back") ?? "",
                                image: entry.url("image"))
            }
            return .flip(Flip(title: reader.string("title"), cards: cards))

        case "checklist":
            // An item is a string or `{text, group}`; both arrive, and neither is dropped.
            let items = reader.array("items").compactMap { entry -> ChecklistItem? in
                if let text = BlocksFormat.text(entry.string) {
                    return ChecklistItem(text: text)
                }
                guard let fields = BlocksReader(entry), let text = fields.string("text") else { return nil }
                return ChecklistItem(text: text, group: fields.string("group"))
            }
            return .checklist(Checklist(title: reader.string("title"),
                                        numbered: reader.bool("numbered") ?? false,
                                        items: items))

        case "form":
            let fields = reader.objects("fields").compactMap { entry -> FormField? in
                guard let label = entry.string("label") else { return nil }
                // Like the shared fixture's radio and checkbox options, a bare string
                // means the same value and label. Objects can provide separate labels and notes.
                let options = entry.array("options").compactMap { raw -> FormOption? in
                    if let text = BlocksFormat.text(raw.string) {
                        return FormOption(value: text, label: text)
                    }
                    guard let option = BlocksReader(raw) else { return nil }
                    if let text = BlocksFormat.text(option.raw("value")?.string) {
                        return FormOption(value: text, label: option.string("label") ?? text,
                                          note: option.string("note"))
                    }
                    guard let text = option.string("label") else { return nil }
                    return FormOption(value: text, label: text, note: option.string("note"))
                }
                return FormField(id: entry.string("id") ?? label,
                                 kind: FormFieldKind(wire: entry.string("kind")),
                                 label: label,
                                 value: entry.raw("value").flatMap(Self.formValue),
                                 required: entry.bool("required") ?? false,
                                 group: entry.string("group"),
                                 options: options,
                                 min: entry.number("min"),
                                 max: entry.number("max"),
                                 step: entry.number("step"),
                                 unit: entry.string("unit"),
                                 placeholder: entry.string("placeholder"),
                                 multiline: entry.bool("multiline") ?? false)
            }
            return .form(Form(id: reader.string("id"),
                              title: reader.string("title"),
                              fields: fields))

        case "calculator":
            let inputs = reader.objects("inputs").compactMap(Self.calculatorInput)
            let outputs = reader.objects("outputs").compactMap { entry -> CalculatorOutput? in
                guard let label = entry.string("label"), let formula = entry.string("formula") else { return nil }
                return CalculatorOutput(label: label, formula: formula, unit: entry.string("unit"))
            }
            return .calculator(Calculator(inputs: inputs,
                                          outputs: outputs,
                                          chart: reader.object("chart").flatMap(Self.calculatorChart)))

        case "simulate":
            let t = reader.object("t")
            let values = (reader.object("values")?.fields ?? [:]).compactMapValues { $0.number }
            let view = reader.object("view")
            let piles = (view?.objects("piles") ?? []).compactMap { entry -> SimulatePile? in
                guard let name = entry.string("name"), let formula = entry.string("formula") else { return nil }
                return SimulatePile(name: name, formula: formula, adds: entry.string("adds"))
            }
            return .simulate(Simulate(title: reader.string("title"),
                                      tName: t?.string("name") ?? "t",
                                      tTo: t?.number("to") ?? 10,
                                      tStep: t?.number("step") ?? 1,
                                      tUnit: t?.string("unit"),
                                      speed: t?.number("speed"),
                                      inputs: reader.objects("inputs").compactMap(Self.calculatorInput),
                                      values: values,
                                      view: SimulateView(kind: view?.string("kind"),
                                                         per: view?.number("per"),
                                                         start: view?.number("start"),
                                                         piles: piles),
                                      unit: reader.string("unit"),
                                      source: reader.string("source")))

        case "callout":
            guard let text = reader.string("text") else { return .unknown(type: type, raw: value.compactJSON) }
            return .callout(Callout(tone: reader.string("tone"),
                                    title: reader.string("title"),
                                    text: text))

        case "actions":
            let items = reader.objects("items").compactMap { entry -> ActionItem? in
                guard let label = entry.string("label"), let run = entry.string("run") else { return nil }
                return ActionItem(label: label, run: run)
            }
            return .actions(items)

        case "tiles":
            let tiles = reader.objects("items").compactMap { entry -> Tile? in
                guard let title = entry.string("title") else { return nil }
                return Tile(title: title,
                            subtitle: entry.string("subtitle"),
                            image: entry.url("image"),
                            icon: entry.string("icon"),
                            ask: entry.string("ask"),
                            run: entry.string("run"))
            }
            return .tiles(tiles)

        case "images":
            let images = reader.objects("images").compactMap { entry -> ImageItem? in
                guard let url = entry.url("url") else { return nil }
                return ImageItem(url: url, caption: entry.string("caption"), source: entry.string("source"))
            }
            return .images(Images(title: reader.string("title"), images: images))

        case "source":
            guard let text = reader.string("text") else { return .unknown(type: type, raw: value.compactJSON) }
            return .source(Source(text: text, url: reader.url("url")))

        case "file":
            guard let name = reader.string("name"), let url = reader.url("url") else {
                return .unknown(type: type, raw: value.compactJSON)
            }
            return .file(FileBlock(name: name,
                                    url: url,
                                    size: reader.number("size"),
                                    mime: reader.string("mime"),
                                    title: reader.string("title")))

        case "heading":
            guard let text = reader.string("text") else { return .unknown(type: type, raw: value.compactJSON) }
            return .heading(text)

        case "text":
            guard let text = reader.string("text") else { return .unknown(type: type, raw: value.compactJSON) }
            return .text(text)

        case "stat":
            guard let label = reader.string("label") else { return .unknown(type: type, raw: value.compactJSON) }
            return .stat(Stat(label: label,
                              value: Self.valueText(reader),
                              unit: reader.string("unit"),
                              change: reader.number("change"),
                              changeUnit: reader.string("change_unit")))

        case "divider":
            return .divider

        case "badge":
            guard let text = reader.string("text") else { return .unknown(type: type, raw: value.compactJSON) }
            return .badge(Badge(text: text, tone: reader.string("tone")))

        case "link":
            guard let text = reader.string("text"), let url = reader.url("url") else {
                return .unknown(type: type, raw: value.compactJSON)
            }
            return .link(Link(text: text, url: url))

        case "button":
            guard let label = reader.string("label") else { return .unknown(type: type, raw: value.compactJSON) }
            return .button(Button(label: label, run: reader.string("run"), url: reader.url("url")))

        case "image":
            return .image(ImageBlock(url: reader.url("url"), caption: reader.string("caption")))

        case "bar":
            guard let label = reader.string("label"), let value = reader.number("value") else {
                return .unknown(type: type, raw: value.compactJSON)
            }
            return .bar(Bar(label: label, value: value, max: reader.number("max"), unit: reader.string("unit")))

        default:
            // Never dropped, never a crash: the type and the raw block travel together.
            return .unknown(type: type, raw: value.compactJSON)
        }
    }

    /// A display value that may be a number or a string (`kpis.value`, `list.items[].value`).
    private static func valueText(_ reader: BlocksReader) -> String {
        if let number = reader.number("value") { return BlocksFormat.display(number) }
        return reader.raw("value")?.string ?? ""
    }

    private static func rawTypeName(_ value: BlocksJSON) -> String {
        (value.object?["type"]?.string ?? "").lowercased()
    }

    private static func formValue(_ value: BlocksJSON) -> FormValue? {
        if let text = value.string { return .text(text) }
        if let number = value.number { return .number(number) }
        if let flag = value.bool { return .flag(flag) }
        return nil
    }

    private static func calculatorInput(_ reader: BlocksReader) -> CalculatorInput? {
        guard let id = reader.string("id") else { return nil }
        return CalculatorInput(id: id,
                               label: reader.string("label") ?? id,
                               min: reader.number("min") ?? 0,
                               max: reader.number("max") ?? 100,
                               step: reader.number("step") ?? 1,
                               value: reader.number("value") ?? 0,
                               unit: reader.string("unit"))
    }

    private static func calculatorChart(_ reader: BlocksReader) -> CalculatorChart? {
        let x = reader.object("x")
        let series = reader.objects("series").compactMap { entry -> CalculatorSeries? in
            guard let formula = entry.string("formula") else { return nil }
            return CalculatorSeries(name: entry.string("name") ?? formula, formula: formula)
        }
        guard !series.isEmpty else { return nil }
        return CalculatorChart(kind: reader.string("kind"),
                               title: reader.string("title"),
                               unit: reader.string("unit"),
                               xName: x?.string("name") ?? "x",
                               from: x.map { $0.raw("from").map(BlocksFormat.expressionText) ?? "0" } ?? "0",
                               to: x.map { $0.raw("to").map(BlocksFormat.expressionText) ?? "10" } ?? "10",
                               step: x?.number("step") ?? 1,
                               series: series)
    }
}

public extension BlocksFormat {
    /// An axis end that may be written as a number or as a formula: both are expressions, so a number
    /// is simply an expression that needs no inputs.
    static func expressionText(_ value: BlocksJSON) -> String {
        if let number = value.number { return BlocksFormat.number(number) }
        return value.string ?? "0"
    }
}
