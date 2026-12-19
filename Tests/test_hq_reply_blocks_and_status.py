"""Guards for the two HQ-style additions: replies as rounded chat blocks with typed callouts,
and the one-line status row that names the tool in flight beside the bot's own face."""
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class RepliesAreChatBlocks(unittest.TestCase):
    """One rounded reply block per bot reply, rules as quiet space, GFM alerts as callouts."""

    def test_both_shells_wrap_the_assistant_reply(self) -> None:
        self.assertIn(".replyBubble()", read("Apps/DuneMobile/Views/MobileTranscript.swift"))
        self.assertIn(".replyBubble()", read("Apps/DuneMac/Conversation/TranscriptRowView.swift"))

    def test_the_bubble_is_the_reference_geometry(self) -> None:
        chrome = read("Sources/DuneUI/ReplyBlocks.swift")
        self.assertIn("public static let radius: CGFloat = 18", chrome)
        self.assertIn("public struct ReplyBubble: ViewModifier", chrome)
        self.assertIn("Tokens.surface.opacity(0.78)", chrome)
        self.assertIn("public static let spacerHeight: CGFloat = 12", chrome)

    def test_alerts_are_parsed_from_github_markers(self) -> None:
        source = read("Sources/DuneRender/IncrementalMarkdown.swift")
        self.assertIn("case alert(kind: MarkdownAlertKind, text: String)", source)
        self.assertIn('marker.hasPrefix("[!")', source)
        for kind in ("note", "tip", "important", "warning", "caution"):
            self.assertIn(kind, source)

    def test_alert_body_renders_inline_markdown(self) -> None:
        alert = read("Sources/DuneUI/ReplyBlocks.swift").split("public struct ReplyAlertView:", 1)[1]
        self.assertIn("Text(InlineMarkdown.attributedString(text))", alert)

    def test_every_renderer_draws_an_alert_and_spaces_a_rule(self) -> None:
        for path in ("Apps/DuneMobile/Views/MobileMarkdown.swift",
                     "Apps/DuneMac/Conversation/MacBlockView.swift",
                     "Sources/DuneUI/HostMarkdownView.swift"):
            source = read(path)
            self.assertIn("ReplyAlertView(kind: kind, text: text", source, path)
            self.assertIn("Color.clear.frame(height: ReplyChrome.spacerHeight)", source, path)


class StatusNamesTheToolInFlight(unittest.TestCase):
    """The state line reads the current tool in words and wears the bot's own face."""

    def test_a_live_tool_has_a_phrase(self) -> None:
        model = read("Sources/DuneAppKit/AppModel.swift")
        self.assertIn("public var phrase: String { ToolPhrase.phrase(name: name, input: input) }", model)
        self.assertIn("public var currentLiveTool: LiveTool? { liveTools.last(where: { $0.isRunning }) }", model)

    def test_both_shells_hand_the_step_to_the_status_row(self) -> None:
        for path in ("Apps/DuneMobile/Views/ConversationScreen.swift",
                     "Apps/DuneMac/Conversation/TranscriptScroll.swift"):
            self.assertIn("step: model.currentLiveTool?.phrase", read(path), path)

    def test_the_status_row_reels_a_step_change_and_honours_reduce_motion(self) -> None:
        row = read("Sources/DuneUI/WorkingStatus.swift")
        self.assertIn("public static func line(for activity: BotAvatarActivity, step: String? = nil) -> String", row)
        self.assertIn(".timingCurve(0.22, 1, 0.36, 1, duration: 0.24)", row)
        self.assertIn("accessibilityReduceMotion", row)

    def test_a_tool_run_header_uses_the_bot_face_and_the_running_step(self) -> None:
        group = read("Sources/DuneUI/ToolRunGroup.swift")
        self.assertIn("BotAvatarView(identity: bot,", group)
        self.assertIn("ToolPhrase.phrase(name: tool.name, input: tool.args ?? tool.context ?? \"\")", group)
        self.assertIn(".timingCurve(0.22, 1, 0.36, 1, duration: 0.24)", group)

    def test_the_phrase_masks_secrets(self) -> None:
        phrase = read("Sources/DuneKit/ToolPhrase.swift")
        self.assertIn("redact(", phrase)
        self.assertIn("(?i)(bearer", phrase)


if __name__ == "__main__":
    unittest.main()
