"""Guards for the two HQ-style additions: replies as rounded chat blocks with typed callouts,
and the one-line status row that names the tool in flight beside the bot's own face."""
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class RepliesAreChatBlocks(unittest.TestCase):
    def test_table_stops_at_both_native_code_fences(self):
        source = read("Sources/DuneKit/MarkdownTable.swift")
        row = source.split("func isRowLine(", 1)[1].split("return splitCells", 1)[0]
        self.assertIn('!trimmed.hasPrefix("~~~")', row)
        self.assertIn('trimmed.hasPrefix("```")', row)
        self.assertIn('!trimmed.drop(while: { $0 == "`" }).contains("`")', row)

    def test_native_list_markers_limit_digits_in_both_parsers(self):
        for path in ("Sources/DuneRender/IncrementalMarkdown.swift", "Sources/DuneKit/MarkdownTable.swift"):
            self.assertIn("digits.count <= 9", read(path))

    def test_table_stops_before_numbered_steps(self):
        source = read("Sources/DuneKit/MarkdownTable.swift")
        row = source.split("public static func isRowLine", 1)[1].split("return splitCells", 1)[0]
        self.assertIn('Int(digits) != nil', row)
        render = read("Sources/DuneRender/IncrementalMarkdown.swift")
        for marker in (". ", r".\t"):
            self.assertIn(f'rest.hasPrefix("{marker}")', row)
            self.assertIn(f'rest.hasPrefix("{marker}")', render)

    def test_code_fence_limits_closing_indent_to_three_spaces(self):
        source = read("Sources/DuneRender/IncrementalMarkdown.swift")
        self.assertIn('let indent = inner.prefix(3).prefix { $0 == " " }.count', source)
        self.assertIn('let candidate = inner.dropFirst(indent)', source)
        self.assertIn('let closingWidth = candidate.prefix', source)
        self.assertIn('candidate.dropFirst(closingWidth).allSatisfy', source)
        self.assertIn('body.append(contentsOf: inner.dropFirst(remove))', source)

    def test_native_markdown_counts_crlf_bytes_when_resuming(self):
        source = read("Sources/DuneRender/IncrementalMarkdown.swift")
        splitter = source.split("static func splitLines", 1)[1].split("return lines", 1)[0]
        self.assertIn('firstIndex(where: { $0.isNewline })', splitter)
        self.assertIn('text[start..<next].utf8.count', splitter)

    def test_rule_requires_three_matching_markers(self):
        source = read("Sources/DuneRender/IncrementalMarkdown.swift")
        self.assertIn("let ruleLine = line.dropFirst(openingIndent)", source)
        self.assertIn("if let marker = ruleLine.first", source)
        self.assertIn('marker == "-" || marker == "*" || marker == "_"', source)
        self.assertIn(r'ruleLine.filter { $0 != " " && $0 != "\t" }', source)
        self.assertIn('markers.count >= 3', source)
        self.assertIn('markers.allSatisfy({ $0 == marker })', source)

    def test_code_fence_uses_opening_width_for_language_and_close(self):
        source = read("Sources/DuneRender/IncrementalMarkdown.swift")
        self.assertIn("let opener = line.dropFirst(openingIndent)", source)
        self.assertIn("inner.prefix(openingIndent)", source)
        self.assertIn('opener.hasPrefix("~~~")', source)
        self.assertIn('let fenceMarker = opener.first', source)
        self.assertEqual(source.count('prefix { $0 == fenceMarker }'), 2)
        self.assertIn('opener.dropFirst(fenceWidth)', source)
        self.assertIn('closingWidth >= fenceWidth', source)
        self.assertNotIn('if inner.hasPrefix("```")', source)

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
        self.assertIn("let liveToolPhrase = model.currentLiveTool?.phrase",
                      read("Apps/DuneMobile/Views/ConversationScreen.swift"))
        self.assertIn("step: liveToolPhrase",
                      read("Apps/DuneMobile/Chat/ChatRowView.swift"))
        self.assertIn("step: model.currentLiveTool?.phrase",
                      read("Apps/DuneMac/Conversation/TranscriptScroll.swift"))

    def test_the_status_row_reels_a_step_change_and_honours_reduce_motion(self) -> None:
        row = read("Sources/DuneUI/WorkingStatus.swift")
        self.assertIn("public static func line(for activity: BotAvatarActivity, step: String? = nil) -> String", row)
        self.assertIn(".timingCurve(0.22, 1, 0.36, 1, duration: 0.24)", row)
        self.assertIn("accessibilityReduceMotion", row)

    def test_each_shell_has_one_live_status_row_that_never_swaps_views(self) -> None:
        # One WorkingStatus row for the whole turn: with text and without, with a tool running or
        # between calls. The plain TurnStatusLine no longer swaps in when no tool is running —
        # that swap is what made the state word and the live tool line fight.
        for path in ("Apps/DuneMobile/Views/MobileMarkdown.swift",
                     "Apps/DuneMac/Conversation/TranscriptScroll.swift"):
            source = read(path)
            self.assertNotIn("TurnStatusLine(activity: activity", source, path)
            self.assertIn("WorkingStatus(bot: bot, activity: activity, color: color, clock: clock,", source, path)
            self.assertEqual(source.count("step: step"), 1, path)

    def test_the_run_group_header_does_not_repeat_the_status_line(self) -> None:
        # The folded run's header is a count, not a second status row: no face and no phrase there,
        # so the bottom status row is the only place the live call is named.
        group = read("Sources/DuneUI/ToolRunGroup.swift")
        self.assertNotIn("BotAvatarView", group)
        self.assertNotIn("ToolPhrase", group)
        self.assertIn("Circle()", group)

    def test_a_stopped_or_paused_bot_state_wins_over_a_step(self) -> None:
        row = read("Sources/DuneUI/WorkingStatus.swift")
        block = row[row.index("public static func line(for activity"):row.index("public init(bot: String?")]
        self.assertIn("case .waiting, .blocked, .done, .idle:", block)
        # Terminal states return their word before the step is considered; with no live call in
        # flight a working state falls back to its own word ("Working…", "Analysing…",
        # "Thinking…") rather than a blank line.
        self.assertIn("return phrase(for: activity)", block)
        self.assertNotIn('return ""', block)
        self.assertIn("if text.isEmpty {", row)

    def test_a_live_call_is_held_for_a_second_and_kept_between_calls(self) -> None:
        row = read("Sources/DuneUI/WorkingStatus.swift")
        self.assertIn("public static let minimumDwell: TimeInterval = 1.0", row)
        self.assertIn("await holdStep(step, token: stepToken)", row)
        self.assertIn("let wait = reel.offer(next, token: token, at: Date())", row)
        self.assertIn("reel.accept(next, token: token, at: Date())", row)
        self.assertIn("WorkingStatus.line(for: activity, step: reel.shown)", row)
        self.assertIn("if WorkingStatus.isTerminal(now) { reel.clear() }", row)
        self.assertIn("public struct WorkingStepReel: Equatable, Sendable", row)
        # Build 849 follow-up S10: nil (no tool this instant) clears the held call at once, so a
        # completed/aborted tool is never shown as current. The dwell only coalesces running swaps.
        reel = row[row.index("public struct WorkingStepReel"):]
        self.assertIn("guard let candidate, !candidate.isEmpty else {", reel)
        self.assertIn("clear()", reel.split("public mutating func offer", 1)[1].split("if candidate == shown", 1)[0])

    def test_the_phrase_masks_secrets(self) -> None:
        phrase = read("Sources/DuneKit/ToolPhrase.swift")
        self.assertIn("redact(", phrase)
        self.assertIn("(?i)(bearer", phrase)


if __name__ == "__main__":
    unittest.main()


class TheLiveStatusTextShimmers(unittest.TestCase):
    """HQ's sweep across running text: timing, lean, falloff and the gates that stop it."""

    def test_the_row_draws_its_line_through_the_shimmer(self) -> None:
        row = read("Sources/DuneUI/WorkingStatus.swift")
        self.assertIn("StatusShimmerText(text: text,", row)
        self.assertIn("active: shimmering)", row)
        self.assertIn("case .waiting, .blocked, .done, .idle: return false", row)
        self.assertIn(".lineLimit(1)", row)

    def test_the_shimmer_is_the_references_sweep(self) -> None:
        shim = read("Sources/DuneUI/StatusShimmer.swift")
        self.assertIn("public static let speed: CGFloat = 200", shim)
        self.assertIn("public static let rest: Double = 0.1", shim)
        self.assertIn("public static let period: Double = 2", shim)
        self.assertIn("public static let leanDegrees: Double = 15", shim)
        self.assertIn("4 * (fontSize * 0.6) + 80", shim)
        self.assertIn("Gradient.Stop(color: glow.opacity(pair.1 * dim)", shim)
        self.assertIn("TimelineView(.animation(minimumInterval: 1.0 / 30))", shim)
        self.assertIn("if !active || reduceMotion {", shim)
        self.assertIn("truncatingRemainder(dividingBy: Self.period)", shim)
