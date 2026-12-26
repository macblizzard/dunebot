#if canImport(Combine)
import Combine
import Foundation
import DuneKit

/// The high-frequency projection of the open turn. The app model still owns host event routing,
/// session selection and transcript settlement; only the live views subscribe to these frames.
/// This object is intentionally not forwarded through AppModel.objectWillChange.
@MainActor
public final class LiveTurnStore: ObservableObject {
    typealias LiveTurnStep = AppModel.LiveTurnStep
    typealias ThoughtSegment = AppModel.ThoughtSegment

    @Published public private(set) var streamingText: String = ""
    @Published public private(set) var reasoningText: String = ""
    @Published public private(set) var liveTurnSteps: [AppModel.LiveTurnStep] = []

    /// Full reply used at settlement, even if a frame has not delivered it yet.
    private(set) var streamedText: String = ""
    private var streamCoalescer: FrameCoalescer?
    private var pendingReasoningText = ""

    func noteActivityTool(_ callID: String) {
        // A thought that arrived before this tool belongs before it even if no frame fired yet.
        flushPendingReasoning()
        guard !liveTurnSteps.contains(where: { if case .tool(let id) = $0 { return id == callID } else { return false } }) else { return }
        liveTurnSteps.append(.tool(callID))
    }

    /// Consecutive tokens become one frame: the coalescer delivers `streamingText` at most once per
    /// display frame (30 Hz cap), so a 300-token answer is ~30 publishes, not 300 full body passes.
    func appendStreamed(_ text: String) {
        streamedText += text
        TranscriptBuildMeter.recordLiveTextDelta(reasoning: false)
        scheduleLiveFrame()
    }

    /// Retain every delta, but publish the accumulated thought only on the shared frame clock.
    /// Internal mutation helpers also let native tests drive the boundaries without a real clock.
    func appendReasoning(_ text: String) {
        guard !text.isEmpty else { return }
        pendingReasoningText += text
        TranscriptBuildMeter.recordLiveTextDelta(reasoning: true)
        scheduleLiveFrame()
    }

    private func scheduleLiveFrame() {
        if streamCoalescer == nil {
            streamCoalescer = FrameCoalescer { [weak self] in
                guard let self else { return }
                self.flushFrame()
            }
        }
        streamCoalescer?.schedule()
    }

    /// One delivery for the reply and reasoning buffers. Internal for deterministic tests.
    func flushFrame() {
        if streamingText != streamedText {
            streamingText = streamedText
            TranscriptBuildMeter.recordLiveTextPublication(reasoning: false)
        }
        flushPendingReasoning()
    }

    /// Drain all fragments in order. A segment keeps its ID across frames until a tool separates it.
    func flushPendingReasoning() {
        guard !pendingReasoningText.isEmpty else { return }
        let text = pendingReasoningText
        pendingReasoningText = ""
        if case .thought(var segment)? = liveTurnSteps.last {
            segment.text += text
            liveTurnSteps[liveTurnSteps.count - 1] = .thought(segment)
        } else {
            liveTurnSteps.append(.thought(ThoughtSegment(id: "reasoning-\(UUID().uuidString)", text: text)))
        }
        reasoningText += text
        TranscriptBuildMeter.recordLiveTextPublication(reasoning: true)
    }

    /// Discard the old turn's buffered fragments as well as its published timeline. Never cancel
    /// a frame still needed by the reply, which uses the same scheduler.
    func resetLiveReasoning() {
        pendingReasoningText = ""
        if !reasoningText.isEmpty { reasoningText = "" }
        if !liveTurnSteps.isEmpty { liveTurnSteps = [] }
        if streamingText == streamedText { streamCoalescer?.cancel() }
    }

    /// Set both reply copies at once. A commentary seal must not cancel a queued thought.
    func setStreamed(_ value: String) {
        if pendingReasoningText.isEmpty { streamCoalescer?.cancel() }
        streamedText = value
        if streamingText != value { streamingText = value }
    }

}
#endif
