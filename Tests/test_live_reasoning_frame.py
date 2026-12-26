"""Source integration guards for the shared live-frame clock (native behavior in Swift tests)."""
from pathlib import Path
import unittest

MODEL = (Path(__file__).resolve().parents[1] / "Sources/DuneAppKit/AppModel.swift").read_text()


def section(start, end):
    return MODEL.split(start, 1)[1].split(end, 1)[0]


class LiveReasoningFrameTests(unittest.TestCase):
    def test_delta_uses_shared_clock_without_publishing_per_token(self):
        event = section("case .thinkingDelta(let session, let text):", "case .botMessage")
        self.assertIn("appendReasoning(text)", event)
        self.assertNotIn("reasoningText +=", event)
        self.assertNotIn("liveTurnSteps.", event)
        append = section("func appendReasoning(", "private func scheduleLiveFrame()")
        self.assertIn("pendingReasoningText += text", append)
        self.assertIn("scheduleLiveFrame()", append)
        clock = section("private func scheduleLiveFrame()", "func flushPendingReasoning()")
        self.assertIn("self.streamingText = self.streamedText", clock)
        self.assertIn("self.flushPendingReasoning()", clock)

    def test_tool_and_completion_drain_before_consuming_timeline(self):
        tool = section("func noteActivityTool(", "public struct LiveTool")
        self.assertLess(tool.index("flushPendingReasoning()"), tool.index("liveTurnSteps.append"))
        flush = section("private func flushLiveTurnStep()", "/// The agent's task board")
        self.assertLess(flush.index("flushPendingReasoning()"), flush.index("for item in liveTurnSteps"))
        self.assertIn("resetLiveReasoning()", flush)
        completion = section("case .messageComplete(let session, let text):", "case .contextUsage")
        self.assertLess(completion.index("flushLiveTurnStep()"), completion.index("appendAssistantRow("))
        reconnect = section("private func refreshHarnessTurnState(", "/// Retry a dropped connection")
        self.assertLess(reconnect.index("flushLiveTurnStep()"), reconnect.index("appendAssistantRow("))

    def test_reset_and_commentary_seal_do_not_cross_contaminate(self):
        reset = section("func resetLiveReasoning()", "private func setStreamed(")
        self.assertIn('pendingReasoningText = ""', reset)
        self.assertIn('reasoningText = ""', reset)
        self.assertIn("liveTurnSteps = []", reset)
        self.assertIn("if streamingText == streamedText", reset)
        seal = section("private func setStreamed(", "public var visibleStreamingText")
        self.assertIn("if pendingReasoningText.isEmpty { streamCoalescer?.cancel() }", seal)
        switch = section("private func resetForBotSwitch()", "// MARK:")
        self.assertIn("resetLiveReasoning()", switch)
        error = section("case .error(let session, _, let message):", "case .unknown:")
        self.assertIn("resetLiveReasoning()", error)
        request = section("guard !pendingRequests.contains(where: { $0.id == request.id }) else { return }", "case .requestCancelled")
        self.assertLess(request.index("flushPendingReasoning()"), request.index("pendingRequests.append(request)"))
        # Every direct clear of a published thought/timeline must be in the common reset helper.
        self.assertEqual(MODEL.count('reasoningText = ""'), 1)
        self.assertEqual(MODEL.count("liveTurnSteps = []"), 1)

    def test_duplicate_tool_progress_does_not_publish(self):
        event = section("case .toolProgress(let session, let callID, let text):", "case .toolComplete")
        self.assertIn("liveTools[index].output != text", event)


if __name__ == "__main__":
    unittest.main()
