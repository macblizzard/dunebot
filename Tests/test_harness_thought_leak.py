"""A harness bot's reasoning is never its reply — the guards that keep it that way.

The bug this file exists for: ACP streams the model's reasoning as `agent_thought_chunk`, and the
turn pipeline used to read *any* text chunk as the answer, so a bot's internal monologue ("The user
says 'count to five'. Simple request…") was published on `message.delta`, written to the assistant
row and shown as its reply. The kind is the only thing that tells the two apart — both chunks carry
`content: {"type": "text"}` — so the mapping has to match on it explicitly, everywhere.

These are source assertions, like the rest of `Tests/`: the behaviour is proved in Rust, where it
runs — `duned/tests/harness_turn.rs` drives the real daemon against the fake ACP child and asserts
the events, the stored transcript and the roster preview. Swift does not build on this host, so the
app-side mapping is pinned here.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
HARNESS = (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
ACP = (ROOT / "duned" / "src" / "harness" / "acp.rs").read_text(encoding="utf-8")
WEB_TURN = (ROOT / "duned" / "src" / "web" / "turn.rs").read_text(encoding="utf-8")
PREVIEWS = (ROOT / "duned" / "src" / "previews.rs").read_text(encoding="utf-8")
STORE = (ROOT / "duned" / "src" / "store.rs").read_text(encoding="utf-8")
EVENTS_CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
HARNESS_DOC = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")

ASSISTANT_ARM = "harness::acp::SessionUpdate::ASSISTANT_TEXT =>"
THOUGHT_ARM = "harness::acp::SessionUpdate::THOUGHT"
TOOL_ARM = "other if other.starts_with"


def slice_between(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when either is gone — a removed guard fails its test."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def emit_closure() -> str:
    """`drive_turn`'s emit closure: the one place an update becomes an app-visible event."""
    return slice_between(TURN, "let mut emit = move |event: Value| {", "// The ceiling:")


class TheMappingMatchesOnKind(unittest.TestCase):
    """Only `agent_message_chunk` becomes `message.delta`, and the arm says so by name."""

    def test_the_assistant_arm_publishes_the_delta(self) -> None:
        arm = slice_between(emit_closure(), ASSISTANT_ARM, THOUGHT_ARM)
        self.assertIn("message.delta", arm)
        self.assertIn("words.push_str", arm, "the answer is what the turn accumulates")

    def test_the_thought_arm_has_its_own_event_and_no_accumulation(self) -> None:
        arm = slice_between(emit_closure(), THOUGHT_ARM, TOOL_ARM)
        self.assertIn('"message.thought"', arm)
        self.assertNotIn(
            "words.push_str",
            arm,
            "reasoning must never be accumulated into the answer",
        )
        self.assertNotIn('"message.delta"', arm)

    def test_no_branch_defaults_a_text_chunk_into_the_reply(self) -> None:
        closure = emit_closure()
        # The old shape: read `text`, and if it is non-empty publish it — no kind consulted.
        self.assertNotIn(
            'let text = event.get("text").and_then(Value::as_str).unwrap_or("");\n                if !text.is_empty()',
            closure,
            "a text chunk is being published without asking what kind it is",
        )
        # And the kind match is on the update's own discriminator, not on a guess.
        self.assertIn("let session_update = event.get(\"kind\")", closure)
        self.assertIn("match session_update {", closure)

    def test_the_gateway_event_splits_answer_from_reasoning(self) -> None:
        body = slice_between(HARNESS, "pub fn update_event(", "\n/// Somebody who can answer")
        self.assertTrue(body, "update_event is gone: a caller would be back to reading `text`")
        self.assertIn("update.class()", body, "the classification must come from the discriminator")
        assistant = slice_between(body, "acp::UpdateClass::AssistantText =>", "acp::UpdateClass::Thought =>")
        self.assertIn('event["text"]', assistant)
        thought = slice_between(body, "acp::UpdateClass::Thought =>", "acp::UpdateClass::ToolCall")
        self.assertIn('event["thought"]', thought)
        self.assertNotIn('event["text"]', thought, "reasoning was put on `text`: it would be the reply")
        # The blanket `"text": update.text()` on every update is what leaked in the first place.
        self.assertNotIn('"text": update.text()', HARNESS)

    def test_the_classification_is_by_name(self) -> None:
        for kind in (
            '"agent_message_chunk"',
            '"agent_thought_chunk"',
            '"agent_thought"',
            '"tool_call"',
            '"tool_call_update"',
            '"plan"',
        ):
            self.assertIn(kind, ACP, f"{kind} is not classified by name")
        classes = slice_between(ACP, "pub fn class(&self)", "/// The `session/update` kinds")
        self.assertIn("UpdateClass::AssistantText", classes)
        self.assertIn("UpdateClass::Thought", classes)
        self.assertIn("UpdateClass::Other", classes, "an unknown kind must fall through, not become the answer")

    def test_the_web_turn_accumulates_only_the_answer(self) -> None:
        self.assertIn("kind == harness::acp::SessionUpdate::ASSISTANT_TEXT", WEB_TURN)
        self.assertNotIn('kind == "agent_message_chunk"', WEB_TURN, "the literal came back: use the constant")


class ThoughtNeverReachesTheTranscriptOrThePreview(unittest.TestCase):
    """The stored conversation and the roster's `last` line are the answer, never the reasoning."""

    def test_the_stored_text_is_the_accumulated_answer(self) -> None:
        self.assertIn('let text = words.lock().map(|w| w.clone()).unwrap_or_default();', TURN)
        self.assertIn("finish_harness_message(&bot, assistant_id, &text)", TURN)
        # `words` is fed by exactly one push (the assistant arm), so no second writer can exist.
        self.assertEqual(emit_closure().count("words.push_str("), 1)

    def test_no_store_call_mentions_reasoning(self) -> None:
        for needle in ("message.thought", "agent_thought", "thought"):
            self.assertNotIn(
                needle,
                PREVIEWS,
                "the roster preview reads a thought: it must read stored answer rows only",
            )
        # …and the store itself has no thought concept to store: its preview query reads the two
        # roles a conversation is made of.
        preview = slice_between(STORE, "pub fn harness_preview", "pub fn harness_unread")
        self.assertIn("role IN ('user','assistant')", preview)

    def test_no_reply_is_an_error_not_an_empty_answer(self) -> None:
        self.assertIn('"harness_no_reply"', TURN)
        branch = slice_between(TURN, "let answered =", "Err(error) => {")
        self.assertIn("remove_harness_message(&bot, assistant_id)", branch)
        self.assertLess(
            branch.index("remove_harness_message"),
            branch.index("message.done"),
            "the empty row is withdrawn before any completion is published",
        )


class TheAppsFoldReasoningUnderTheAnswer(unittest.TestCase):
    """Swift does not build here, so the app-side mapping is pinned at the source."""

    def test_message_thought_is_the_thinking_stream(self) -> None:
        thought = slice_between(EVENTS_CLIENT, 'case "message.thought":', "case ")
        self.assertIn("thinkingDelta", thought, "reasoning has no destination: it would be dropped")
        self.assertNotIn("messageDelta", thought, "reasoning reaches the answer bubble: that is the bug")

    def test_message_delta_is_still_the_answer(self) -> None:
        delta = slice_between(EVENTS_CLIENT, 'case "message.delta":', 'case "')
        self.assertIn(".messageDelta", delta)
        self.assertNotIn("thinkingDelta", delta)


class TheDocNamesEveryKind(unittest.TestCase):
    def test_the_paragraph_lists_the_kinds_and_their_destinations(self) -> None:
        self.assertIn("### Where each `session/update` goes", HARNESS_DOC)
        paragraph = slice_between(HARNESS_DOC, "### Where each `session/update` goes", "### The transcript")
        for needle in ("agent_message_chunk", "agent_thought_chunk", "tool_call", "plan", "message.thought"):
            self.assertIn(needle, paragraph)


if __name__ == "__main__":
    unittest.main()
