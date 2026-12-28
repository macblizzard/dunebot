#if canImport(Combine)
import Combine
import DuneKit

/// Separate board observation so a composer need not redraw for unrelated command output.
@MainActor
public final class LiveTaskBoardStore: ObservableObject {
    @Published public private(set) var board: TodoBoard?

    fileprivate func update(_ next: TodoBoard?) {
        if board != next { board = next }
    }
}

/// Ordered live tool cards. The AppModel still owns event routing, timeline ordering and
/// settlement; this store owns the mutable cards and publishes only meaningful changes.
@MainActor
public final class LiveToolStore: ObservableObject {
    typealias LiveTool = AppModel.LiveTool

    @Published public private(set) var tools: [AppModel.LiveTool] = []
    public let boardState = LiveTaskBoardStore()

    /// Combine consumers that read the model synchronously need the committed value, not
    /// @Published's willSet notification. This sends once after cards and board are settled.
    private let didChange = CurrentValueSubject<Void, Never>(())
    public var settledChanges: AnyPublisher<Void, Never> { didChange.eraseToAnyPublisher() }

    /// Match the transcript row IDs, not the raw wire call IDs.
    public var runningRowIDs: Set<String> {
        Set(tools.lazy.filter(\.isRunning).map { "tool-\($0.id)" })
    }

    private struct BoardPayload: Equatable {
        let input: String
        let output: String?
    }
    private var lastBoardPayload: BoardPayload?

    func start(callID: String, name: String, input: String) {
        if let index = tools.firstIndex(where: { $0.id == callID }) {
            var next = tools[index]
            // Idempotence: a replayed/late start must never resurrect a call that already
            // completed, nor overwrite its recorded output or original arguments.
            guard next.isRunning else { return }
            if !name.isEmpty, next.name.isEmpty || next.name == "unknown tool" { next.name = name }
            if next.input.isEmpty, !input.isEmpty { next.input = input }
            replace(at: index, with: next)
        } else {
            append(LiveTool(id: callID, name: name.isEmpty ? "unknown tool" : name, input: input))
        }
    }

    func progress(callID: String, text: String) {
        guard let index = tools.firstIndex(where: { $0.id == callID }),
              tools[index].isRunning,
              tools[index].output != text else { return }
        var next = tools[index]
        next.output = text
        replace(at: index, with: next)
    }

    func complete(callID: String, name: String?, output: String?, durationMS: Int?) {
        if let index = tools.firstIndex(where: { $0.id == callID }) {
            // Duplicate terminal events are ignored: never regress/overwrite a settled call.
            guard tools[index].isRunning else { return }
            var next = tools[index]
            if let name, !name.isEmpty { next.name = name }
            next.output = output ?? next.output
            next.isRunning = false
            next.durationMS = durationMS ?? next.durationMS
            replace(at: index, with: next)
        } else {
            // A resumed event stream may only deliver the completion.
            append(LiveTool(id: callID, name: (name?.isEmpty == false ? name : nil) ?? "unknown tool",
                            output: output, isRunning: false, durationMS: durationMS))
        }
    }

    func clear() {
        guard !tools.isEmpty else { return }
        tools = []
        settle()
    }

    private func append(_ tool: LiveTool) {
        tools.append(tool)
        settle()
    }

    private func replace(at index: Int, with next: LiveTool) {
        guard tools[index] != next else { return }
        tools[index] = next
        settle()
    }

    private func settle() {
        // Only the latest todo call can change the live board. The result wins over its
        // arguments, exactly as TodoBoard.board(from:live:) did for the projected tool row.
        let payload = tools.last(where: { TodoBoard.isTodoList($0.name) })
            .map { BoardPayload(input: $0.input, output: $0.output) }
        if payload != lastBoardPayload {
            lastBoardPayload = payload
            let board = payload.flatMap { value in
                value.output.flatMap(TodoBoard.parse) ?? TodoBoard.parse(value.input)
            }
            boardState.update(board)
        }
        didChange.send(())
    }
}

/// Memoize even a nil historical board until an actual transcript write (including a same-ID
/// replacement or a prepend). Does not accumulate rows and never outlives the loaded transcript.
struct HistoricalTaskBoardMemo {
    private var cached: TodoBoard??

    mutating func invalidate() { cached = nil }

    mutating func board(from entries: [TranscriptEntry]) -> TodoBoard? {
        if let cached { return cached }
        let board = TodoBoard.board(from: entries)
        cached = .some(board)
        return board
    }
}
#endif
