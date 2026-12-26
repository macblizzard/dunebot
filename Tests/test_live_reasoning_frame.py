"""Source integration guards for the shared live-frame clock (native behavior in Swift tests)."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text()
STORE = (ROOT / "Sources/DuneAppKit/LiveTurnStore.swift").read_text()


def section(start, end, source=MODEL):
    return source.split(start, 1)[1].split(end, 1)[0]


class LiveReasoningFrameTests(unittest.TestCase):
    def test_delta_uses_shared_clock_without_publishing_per_token(self):
        event = section("case .thinkingDelta(let session, let text):", "case .botMessage")
        self.assertIn("appendReasoning(text)", event)
        self.assertNotIn("reasoningText +=", event)
        self.assertNotIn("liveTurnSteps.", event)
        append = section("func appendReasoning(", "private func scheduleLiveFrame()", STORE)
        self.assertIn("pendingReasoningText += text", append)
        self.assertIn("scheduleLiveFrame()", append)
        clock = section("private func scheduleLiveFrame()", "func flushPendingReasoning()", STORE)
        self.assertIn("self.flushFrame()", clock)
        self.assertIn("streamingText = streamedText", clock)
        self.assertIn("flushPendingReasoning()", clock)

    def test_tool_and_completion_drain_before_consuming_timeline(self):
        tool = section("func noteActivityTool(", "func appendStreamed(", STORE)
        self.assertLess(tool.index("flushPendingReasoning()"), tool.index("liveTurnSteps.append"))
        flush = section("private func flushLiveTurnStep()", "/// The agent's task board")
        self.assertLess(flush.index("flushPendingReasoning()"), flush.index("for item in liveTurnSteps"))
        self.assertIn("resetLiveReasoning()", flush)
        completion = section("case .messageComplete(let session, let text):", "case .contextUsage")
        self.assertLess(completion.index("flushLiveTurnStep()"), completion.index("appendAssistantRow("))
        reconnect = section("private func refreshHarnessTurnState(", "/// Retry a dropped connection")
        self.assertLess(reconnect.index("flushLiveTurnStep()"), reconnect.index("appendAssistantRow("))

    def test_reset_and_commentary_seal_do_not_cross_contaminate(self):
        reset = section("func resetLiveReasoning()", "func setStreamed(", STORE)
        self.assertIn('pendingReasoningText = ""', reset)
        self.assertIn('reasoningText = ""', reset)
        self.assertIn("liveTurnSteps = []", reset)
        self.assertIn("if streamingText == streamedText", reset)
        seal = section("func setStreamed(", "\n}", STORE)
        self.assertIn("if pendingReasoningText.isEmpty { streamCoalescer?.cancel() }", seal)
        switch = section("private func resetForBotSwitch()", "// MARK:")
        self.assertIn("resetLiveReasoning()", switch)
        error = section("case .error(let session, _, let message):", "case .unknown:")
        self.assertIn("resetLiveReasoning()", error)
        request = section("guard !pendingRequests.contains(where: { $0.id == request.id }) else { return }", "case .requestCancelled")
        self.assertLess(request.index("flushPendingReasoning()"), request.index("pendingRequests.append(request)"))
        # Every direct clear of a published thought/timeline must be in the common reset helper.
        self.assertEqual(STORE.count('reasoningText = ""'), 1)
        self.assertEqual(STORE.count("liveTurnSteps = []"), 1)

    def test_only_live_consumers_observe_live_frames(self):
        self.assertIn("public let liveTurn = LiveTurnStore()", MODEL)
        self.assertNotIn("@Published public private(set) var streamingText", MODEL)
        self.assertNotIn("@Published public private(set) var reasoningText", MODEL)
        self.assertNotIn("@Published public private(set) var liveTurnSteps", MODEL)
        self.assertNotIn("liveTurn.objectWillChange", MODEL)
        phone = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()
        mac = (ROOT / "Apps/DuneMac/Conversation/TranscriptScroll.swift").read_text()
        pane = (ROOT / "Apps/DuneMac/Conversation/ConversationPane.swift").read_text()
        coordinator = (ROOT / "Apps/DuneMobile/Views/LiveActivityCoordinator.swift").read_text()
        cell = (ROOT / "Apps/DuneMobile/Chat/ChatRowView.swift").read_text()
        self.assertIn("@ObservedObject private var liveTurn: LiveTurnStore", phone)
        self.assertIn("ObservedObject(wrappedValue: model.liveTurn)", phone)
        self.assertIn("@ObservedObject var liveTurn: LiveTurnStore", mac)
        self.assertIn("liveTurn: model.liveTurn", pane)
        self.assertIn("model.liveTurn.$streamingText", coordinator)
        self.assertIn("model.liveTurn.$reasoningText", coordinator)
        self.assertIn("MobileStreamingBubble(text: streamingText,", cell)
        # Check the actual call site, not a stray argument elsewhere in the file.
        row_builder = phone.split("private var chatTableRows:", 1)[1].split("/// The empty chat.", 1)[0]
        cell_init = row_builder.split("let view = ChatRowView(", 1)[1].split(".environmentObject(app)", 1)[0]
        self.assertIn("streamingText: row.id == Self.streamingSearchID ? liveText", cell_init)
        self.assertEqual(phone.count("streamingText: row.id == Self.streamingSearchID ? liveText"), 1)
        banner = phone.split(".mobileConnectionBanner(", 1)[1].split(".environment(", 1)[0]
        self.assertNotIn("streamingText:", banner)

    def test_duplicate_tool_progress_does_not_publish(self):
        event = section("case .toolProgress(let session, let callID, let text):", "case .toolComplete")
        self.assertIn("liveToolStore.progress(callID: callID, text: text)", event)
        self.assertIn("tools[index].output != text", (ROOT / "Sources/DuneAppKit/LiveToolStore.swift").read_text())


if __name__ == "__main__":
    unittest.main()
