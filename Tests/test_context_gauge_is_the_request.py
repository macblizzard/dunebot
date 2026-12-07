"""The composer's context counter is the request in flight, not the conversation's spend.

The complaint, measured on a live host: the row read `263k/1M` where the request the engine had been
handed was about `149k`. The frame's `context_used` was

    usage.input_tokens + usage.output_tokens

— the turn's *spend*. The engine's numbers are cumulative-ish, and the answer is not the context, so
the pair described neither the window nor the request: it grew with every token the model generated.

The rule now, in order of preference, and it is the same on every surface because it lives in the host:

1. **The engine's own gauge.** ACP agents may send `session/update` with
   `sessionUpdate: "usage_update"` carrying `used` and `size` (the dialects that spell them
   `usedTokens` / `sizeTokens` are accepted). The last one seen during a turn is recorded on the
   outcome and published as `context_used` / `context_max`.
2. **Otherwise the prompt's own size** — `usage.input_tokens` *alone*, the context the engine was
   handed. Never `input + output`.
3. **The window** is the usage update's `size` when there is one, else the model's context window
   from the driver's registry, else `null` (the row prints the count with no denominator).
4. **The spend row is untouched.** `input_tokens` / `output_tokens` / `total_tokens` /
   `session_total_tokens` / `session_turns` still mean what they meant; the apps keep them in the
   tooltip.

What each guard is for:

* **One number, one meaning.** The frame cannot carry the sum again: no `input_tokens +
  output_tokens` anywhere on the path to `context_used`.
* **A gauge is not a reply.** A `usage_update` is classified `Usage` and carries no `text`, so a
  token count can never be drawn (or stored) as something the bot said.
* **The engine wins when it speaks**, and the fallback is the prompt, not the spend.
* **The doc says it in one sentence**, so the next person does not re-derive the rule from the diff.
* **Both apps read the same pair**, and the row's formatting (`123k/1M`) is unchanged — the fix is in
  the host, which covers the Mac and the iPhone at once.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


HARNESS_TURN = read("duned", "src", "harness_turn.rs")
WEB_TURN = read("duned", "src", "web", "turn.rs")
ACP = read("duned", "src", "harness", "acp.rs")
HARNESS = read("duned", "src", "harness", "mod.rs")
USAGE_ROUTE = read("duned", "src", "usage.rs")
DOC = read("docs", "HARNESS.md")

ROW = read("Sources", "DuneUI", "ComposerSessionRow.swift")
PILL = read("Sources", "DuneUI", "ComposerModelPill.swift")
DECODER = read("Sources", "DuneKit", "BotEventsClient.swift")
MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
MAC_BAR = read("Apps", "DuneMac", "Conversation", "MacComposerBar.swift")
PHONE_SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
WEB_MOD = read("duned", "src", "web", "mod.rs")
WEB_JS = read("duned", "src", "web", "assets.rs")


def code(text: str) -> str:
    """The source with its `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def norm(text: str) -> str:
    """Whitespace collapsed, so a sentence guard survives a re-wrap."""
    return re.sub(r"\s+", " ", text)


class TheFrameCountsTheRequestNotTheSpend(unittest.TestCase):
    def test_no_frame_adds_the_generation_to_the_context(self) -> None:
        for source, name in ((HARNESS_TURN, "the harness turn frame"),
                             (WEB_TURN, "the web turn frame")):
            with self.subTest(frame=name):
                body = code(source)
                self.assertNotIn("usage.input_tokens + usage.output_tokens", body,
                                 f"{name} is back to the spend: the answer is not the context")
                self.assertNotIn('"context_used": usage.input_tokens', body,
                                 f"{name} names no gauge: it must go through the one helper")

    def test_the_frame_is_built_from_the_one_gauge_helper(self) -> None:
        # The order of preference lives in `harness::context_gauge` and nowhere else; the frames only
        # hand it the engine's number and the registry's window.
        self.assertIn("pub fn context_gauge(", HARNESS)
        self.assertIn("harness::context_gauge(Some(&usage), engine_context, window)", HARNESS_TURN)
        self.assertIn("crate::harness::context_gauge(Some(&usage), outcome.context, window)",
                      WEB_TURN)
        # …and the engine's number is what the turn recorded, not a field read off the frame. A
        # continued turn carries it forward (`last_context = joined.context`) so the gauge is the
        # newest attempt's occupancy, not the sum of what the continuation spent.
        self.assertIn("last_context = joined.context;", HARNESS_TURN)
        self.assertRegex(HARNESS_TURN,
                         r"usage_frame\(\s*usage,\s*&totals,\s*last_context,\s*window,",
                         "the frame is handed the recorded context, not a re-read of the usage block")
        self.assertIn("outcome.context,", WEB_TURN)

    def test_the_fallback_is_the_prompt_alone(self) -> None:
        # `input_tokens` alone when no usage update arrived, and the registry window as the fallback
        # denominator. This is the line that answers "149k, not 263k".
        gauge = HARNESS.split("pub fn context_gauge(", 1)[1].split("\n}", 1)[0]
        self.assertIn("Some((used, size)) => (used, Some(size))", gauge)
        self.assertIn("usage.map(|u| u.input_tokens).unwrap_or(0)", gauge)
        self.assertNotIn("output_tokens", gauge,
                         "the fallback must not be able to reach the generation")

    def test_the_spend_row_is_untouched(self) -> None:
        frame = HARNESS_TURN.split("fn usage_frame(", 1)[1].split("\n}", 1)[0]
        for field in ('"input_tokens"', '"output_tokens"', '"total_tokens"', '"cost_usd"',
                      '"session_total_tokens"', '"session_total_cost_usd"', '"session_turns"'):
            self.assertIn(field, frame, f"the spend row lost {field}")
        # The gauge is its own pair, from the helper.
        self.assertIn('"context_used": context_used', frame)
        self.assertIn('"context_max": context_max', frame)


class TheEngineGaugeIsModelled(unittest.TestCase):
    def test_the_usage_update_has_a_class_of_its_own(self) -> None:
        self.assertIn('pub const USAGE: &\'static str = "usage_update";', ACP)
        self.assertIn("Self::USAGE => UpdateClass::Usage,", ACP)
        usage_class = ACP.split("pub enum UpdateClass {", 1)[1].split("\n}", 1)[0]
        self.assertIn("Usage,", usage_class,
                      "an unclassified usage update would fall into `Other` and be dropped")

    def test_both_field_spellings_are_read(self) -> None:
        helper = ACP.split("pub fn usage(&self)", 1)[1].split("\n    }", 1)[0]
        self.assertIn('["used", "usedTokens", "used_tokens"]', helper)
        self.assertIn('["size", "sizeTokens", "size_tokens"]', helper)
        self.assertIn("(size > 0).then_some((used, size))", helper,
                      "a window of zero is not a denominator")

    def test_the_last_gauge_of_the_turn_reaches_the_outcome(self) -> None:
        outcome = HARNESS.split("pub struct TurnOutcome {", 1)[1].split("\n}", 1)[0]
        self.assertIn("pub context: Option<(u64, u64)>,", outcome)
        # Both the streaming loop and the drain that picks up whatever was queued behind the reply,
        # and both through the watch that strips a running session total down to one request.
        self.assertEqual(HARNESS.count("if let Some(gauge) = observe_gauge(&session_id, seen) {"), 2,
                         "a usage update queued behind the final reply must still be recorded")
        self.assertEqual(HARNESS.count("context = Some(gauge);"), 2)

    def test_a_usage_update_is_never_text(self) -> None:
        # Classified out of the reply on the update event…
        arm = HARNESS.split("pub fn update_event(", 1)[1].split("\n    event", 1)[0]
        self.assertIn("acp::UpdateClass::Usage", arm,
                      "a usage gauge in `text` would be drawn as the bot's answer")
        # …and the stream has exactly one source: the answer chunk. Every other kind — the usage
        # update included — falls to the arm that publishes nothing.
        shipped = HARNESS_TURN.split("#[cfg(test)]", 1)[0]
        producers = re.findall(r'hub\(\)\.publish\(\s*&emit_bot,\s*"message\.delta"', shipped)
        self.assertEqual(len(producers), 1,
                         "a second producer of `message.delta` is a second definition of the answer")
        answer_arm = HARNESS_TURN.split("SessionUpdate::ASSISTANT_TEXT => {", 1)[1].split(
            "SessionUpdate::THOUGHT", 1)[0]
        self.assertIn('"message.delta"', answer_arm)
        self.assertIn("_ => {}", code(HARNESS_TURN),
                      "an unclassified update must publish nothing, not fall through to a delta")


class TheOrderIsDocumented(unittest.TestCase):
    def test_the_doc_says_what_the_row_is_in_one_sentence(self) -> None:
        sentence = ("the context of the request in flight, from the agent's `usage_update` when it "
                    "sends one, else the prompt size — never the session total")
        self.assertIn(sentence, norm(DOC),
                      "docs/HARNESS.md must state the rule, not leave it to the diff")

    def test_the_doc_names_the_variant_and_the_fallback(self) -> None:
        body = norm(DOC)
        self.assertIn('sessionUpdate: "usage_update"', body)
        self.assertIn("`input_tokens` **alone**", body)
        self.assertIn("It is never `input + output`", body)
        self.assertIn('`GET /v1/bots/{bot}/usage` answers the same gauge', body)


class TheSnapshotRouteCountsThePromptToo(unittest.TestCase):
    """`GET /v1/bots/{bot}/usage` between turns answers the same question from the stored row."""

    def test_the_context_block_does_not_sum_the_turn(self) -> None:
        # Both numbers are read in one place — `gauge_for`, which the block and the web page call —
        # and the numerator there is the newest turn's prompt alone.
        block = USAGE_ROUTE.split("pub fn gauge_for(", 1)[1].split("}\n", 1)[0]
        self.assertIn('turn.get("input_tokens").and_then(Value::as_i64)', block)
        self.assertNotIn('"output_tokens"', block,
                         "the reload path must not re-introduce the sum the frame just dropped")
        framed = USAGE_ROUTE.split("fn context_block(", 1)[1].split("}\n", 1)[0]
        self.assertIn("let (used, window) = gauge_for(home, bot, last);", framed)
        self.assertIn('"used": used', framed)
        self.assertIn('"window": window', framed)


class BothAppsDrawTheHostsPair(unittest.TestCase):
    def test_the_apps_draw_the_context_pair_and_format_it_the_same(self) -> None:
        # Neither app computes a context: they draw the pair the daemon reported on the turn's own
        # frame — `context_used` / `context_max` — and the session total stays spend.
        self.assertIn('usage["context_used"]', DECODER)
        self.assertIn(".contextUsage(session: session,", DECODER)
        turn = MODEL.split("case .turnUsage(let session, _, _, let total, let sessionTotal):", 1)[1]
        turn = turn.split("\n        case ", 1)[0]
        self.assertNotIn("claimContextUsage", turn,
                         "the spend is not the gauge: a session total there read `over 1M`")
        self.assertIn("claimContextUsage(used: used, max: max, session: session, botID: selectedBotID)",
                      MODEL)
        self.assertIn("contextMax = window", MODEL)
        for source, name in ((MAC_BAR, "the Mac's composer bar"),
                             (PHONE_SCREEN, "the phone's screen")):
            self.assertIn("used: model.contextUsed", source, name)
            self.assertIn("limit: model.contextMax", source, name)
        # …and the row's formatting is unchanged: `123k/1M`, one number and a slash.
        self.assertIn("SessionLine.context(used: used, limit: limit)", code(ROW))
        self.assertIn('return "\\(TokenCount.short(used))/\\(TokenCount.short(limit))"', PILL)
        self.assertIn("contextUsed = record.used", MODEL)


class ACumulativeReportIsNotAnOccupancy(unittest.TestCase):
    """The second live fault: the row read `9.5M/1M`.

    opencode's ACP adapter reports `usage_update.used` as the sum of every token counter of the
    message it just finished — input, output, reasoning, cache read, cache write — and the cache
    counters grow with the conversation. ACP says `used` is the request's occupancy, so the host took
    the number at face value and divided a session total by the model's window.

    The rule now: a figure larger than the window it names **cannot** be an occupancy. It is read as a
    running total and the newest request is the difference from the previous figure for that session;
    the first report of a session has nothing to subtract from, so it is dropped and the row falls
    back to the prompt's size. Nothing anywhere adds two turns together.
    """

    def test_the_watch_is_the_only_reader_of_a_usage_report(self) -> None:
        watch = HARNESS.split("impl GaugeWatch {", 1)[1].split("\n}\n", 1)[0]
        self.assertIn("pub fn observe(&mut self, (used, size): (u64, u64))", watch)
        # A report that fits the window is taken as given…
        self.assertIn("if used <= size {", watch)
        # …and one that does not is differenced against the last figure for the session.
        self.assertIn("used.checked_sub(previous)", watch)
        self.assertIn("self.running = Some(used);", watch)
        # The subtraction is per session, so two turns in one conversation can be differenced.
        self.assertIn("std::collections::HashMap<String, GaugeWatch>", HARNESS)

    def test_a_first_running_total_is_dropped_rather_than_drawn(self) -> None:
        # With no earlier figure the difference is unknown, and `None` is what makes the caller fall
        # back to the prompt instead of printing a number it cannot defend.
        watch = HARNESS.split("impl GaugeWatch {", 1)[1].split("\n}\n", 1)[0]
        delta = watch.split("let delta = self", 1)[1].split(";\n", 1)[0]
        self.assertIn(".and_then(|previous| used.checked_sub(previous))", delta,
                      "an absent baseline must produce no difference, not the whole total")
        self.assertIn(".filter(|added| *added > 0)", delta,
                      "a report that did not grow describes no new request")

    def test_no_frame_sums_two_turns_into_the_gauge(self) -> None:
        # Both turn pipelines hand the one helper the engine's pair and the registry's window; a
        # second arithmetic rule in a frame is how `input + output` got into the row the first time.
        self.assertIn("harness::context_gauge(Some(&usage), engine_context, window)", HARNESS_TURN)
        self.assertIn("crate::harness::context_gauge(Some(&usage), outcome.context, window)",
                      WEB_TURN)
        for source, name in ((HARNESS_TURN, "the harness turn frame"),
                             (WEB_TURN, "the web turn frame")):
            self.assertNotIn("input_tokens + output_tokens", code(source),
                             f"{name} adds the generation (or the spend) to the occupancy")
            self.assertNotIn("session_total_tokens +", code(source), name)

    def test_a_gauge_past_the_window_is_drawn_at_limit(self) -> None:
        # Web: the server render and the stream write the same word, and the exact pair stays in the
        # title (the page) and the tooltip (the apps).
        gauge = WEB_MOD.split("let gauge = match window {", 1)[1].split("\n    };", 1)[0]
        self.assertIn('Some(limit) if used > limit as i64 => format!("over {}", count_short(limit as i64))',
                      gauge, "the page must not print an impossible `9.5M/1M`")
        script = WEB_JS.split("function setContext(used, window) {", 1)[1].split("\n  }", 1)[0]
        self.assertIn('node.textContent = "over " + shortCount(limit);', script)
        # Apps: one formatter, so the Mac and the iPhone cannot disagree.
        context = PILL.split("public static func context(used: Int?, limit: Int?) -> String? {", 1)[1]
        context = context.split("\n    }", 1)[0]
        self.assertIn('guard used <= limit else { return "over \\(TokenCount.short(limit))" }', context)
        # The bar clamps rather than overflowing its track.
        self.assertIn("return min(1, Double(contextUsed) / Double(contextMax))", MODEL)
        # …and the true number is still spoken: the row's tooltip and label carry both figures.
        self.assertIn('parts.append("\\(used) of \\(limit) tokens of context in this conversation")', ROW)

    def test_the_page_and_the_route_answer_from_one_function(self) -> None:
        # The page used to add the turn's answer to its prompt, which is a third rule for one number.
        self.assertIn("crate::usage::gauge_for(&web.home, bot, last.as_ref())", WEB_MOD)
        self.assertNotIn('part("output_tokens")', WEB_MOD,
                         "the page must not compute its own numerator")
        self.assertIn("pub fn gauge_for(", USAGE_ROUTE)


if __name__ == "__main__":
    unittest.main()
