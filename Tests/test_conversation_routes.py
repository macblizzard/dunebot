"""The conversation capabilities, pinned across the daemon's source.

These routes are what the apps used to get from an engine (`session.title`, `session.archive`,
`session.close`, `session.set_hidden`, `session.create`, `session.steer`, `session.compress`,
`skills.manage`). A Dunebot host has no engine, so every one of them is the daemon's own work: the
store it already owns, and the harness it already spawns. Two properties are easy to lose in a
refactor and impossible to see from a compiled test, so they are read out of the source here:

* **every route is behind the gate** — registered on the ``/v1`` router in ``main.rs``, and calling
  ``require_device`` in its handler (a route that answers before the credential check is an open
  route, not an authenticated one);
* **no conversation route reaches for an engine** — no ``engine_client``, no ``rpc_strict``, no
  ``prompt.submit``, no relay. ``engine_home`` appears only as the directory the attachment planner
  reads, which is a path, not a call.

The behaviour behind the routes is exercised where it runs: ``duned/src/conversation.rs``,
``duned/src/instructions.rs`` and ``duned/src/harness_turn.rs`` have the Rust tests, and
``duned/tests/harness_turn.rs`` drives the real binary against a fake ACP child for a reset, a
compaction, a rename and a persona that reaches a turn.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
CONVERSATION = (ROOT / "duned" / "src" / "conversation.rs").read_text(encoding="utf-8")
INSTRUCTIONS = (ROOT / "duned" / "src" / "instructions.rs").read_text(encoding="utf-8")
TURNS = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
STORE = (ROOT / "duned" / "src" / "store.rs").read_text(encoding="utf-8")
DRIVERS = (ROOT / "duned" / "src" / "harness" / "drivers.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "CONVERSATIONS.md").read_text(encoding="utf-8")

# The route table this task owns: path, verb, handler. Kept as data so a rename or a dropped verb
# fails one readable check instead of a wall of string asserts.
ROUTES = [
    ("/v1/bots/{profile}/conversation/reset", "post", "conversation::reset"),
    ("/v1/bots/{profile}/conversation/archive", "post", "conversation::archive"),
    ("/v1/bots/{profile}/conversation/archived", "get", "conversation::archived"),
    ("/v1/bots/{profile}/conversation/compress", "post", "conversation::compress"),
    ("/v1/bots/{profile}/conversation", "patch", "conversation::patch"),
    ("/v1/bots/{profile}/instructions", "get", "instructions::list"),
    ("/v1/bots/{profile}/instructions", "put", "instructions::put_persona"),
    ("/v1/bots/{profile}/instructions/{name}", "get", "instructions::get_one"),
    ("/v1/bots/{profile}/instructions/{name}", "put", "instructions::put_one"),
    ("/v1/bots/{profile}/messages/{turn_id}/steer", "post", "harness_turn::steer_turn"),
]


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising: a removed handler must fail the check that names it, not take out the
    import of the whole file.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def shape(path: str) -> str:
    """A route path with its parameter *names* erased: `/v1/bots/{profile}/x` and `/v1/bots/{bot}/x`
    are the same route, and the docs spell the bot `{bot}` while axum spells it `{profile}`."""
    return re.sub(r"\{[a-z_]+\}", "{}", path)


def handler_body(source: str, name: str) -> str:
    """The body of `pub async fn name(…)` up to the next top-level item."""
    match = re.search(rf"pub async fn {re.escape(name)}\s*\(", source)
    if not match:
        return ""
    rest = source[match.start():]
    # The next `\n}` at column 0 ends the function; the handler's own body is all indented.
    end = rest.find("\n}\n")
    return rest[: end if end != -1 else len(rest)]


class EveryRouteIsRegisteredBehindTheGate(unittest.TestCase):
    def test_every_route_is_on_the_v1_router_with_its_verb(self):
        for path, verb, handler in ROUTES:
            with self.subTest(path=path, verb=verb):
                self.assertIn(f'"{path}"', MAIN, f"{path} is not registered")
                # The handler appears on the registration that names the path. A window rather than a
                # balanced-paren scan: the two-verb routes (`get(..).put(..)`) close a paren inside.
                at = MAIN.index(f'"{path}"')
                registration = MAIN[at : at + 400]
                self.assertIn(handler, registration, f"{path} does not point at {handler}")

    def test_the_handlers_are_real_and_read_the_device_credential(self):
        for source, name in [
            (CONVERSATION, "reset"),
            (CONVERSATION, "patch"),
            (CONVERSATION, "archive"),
            (CONVERSATION, "archived"),
            (CONVERSATION, "compress"),
            (INSTRUCTIONS, "list"),
            (INSTRUCTIONS, "get_one"),
            (INSTRUCTIONS, "put_persona"),
            (INSTRUCTIONS, "put_one"),
            (TURNS, "steer_turn"),
        ]:
            with self.subTest(handler=name):
                body = handler_body(source, name)
                self.assertTrue(body, f"{name} is gone")
                self.assertIn(
                    "require_device(&st, &headers)?",
                    body,
                    f"{name} answers before the credential check",
                )

    def test_every_conversation_and_instruction_route_serves_only_a_bound_bot(self):
        """An engine bot's conversation is `session.*` over the relay — a 404, never an invented one."""
        for name in ("reset", "patch", "archive", "archived", "compress"):
            with self.subTest(handler=name):
                self.assertIn("require_harness_bot(&st, &bot)?", handler_body(CONVERSATION, name))
        for name in ("list", "get_one", "put_persona", "put_one"):
            with self.subTest(handler=name):
                self.assertIn("require_binding(&st.home, &bot)?", handler_body(INSTRUCTIONS, name))
        # And the shared gate is `has_binding_file`, the same predicate the turn pipeline routes on.
        self.assertIn("binding::has_binding_file(&st.home, bot)", CONVERSATION)
        self.assertIn("binding::has_binding_file(home, bot)", INSTRUCTIONS)


class NoConversationRouteReachesForAnEngine(unittest.TestCase):
    # Anything that would mean "ask the engine instead of doing it here". `engine_home` is excluded on
    # purpose: it is the directory the attachment planner reads (`profiles/`), not a call.
    FORBIDDEN = (
        "engine_client",
        "rpc_strict",
        "prompt.submit",
        "session.title",
        "session.archive",
        "session.compress",
        "engine_ws",
        "relay::",
    )

    def test_the_conversation_routes_do_not_call_an_engine(self):
        for forbidden in self.FORBIDDEN:
            with self.subTest(forbidden=forbidden):
                self.assertNotIn(forbidden, CONVERSATION)
                self.assertNotIn(forbidden, INSTRUCTIONS)

    def test_a_steer_never_falls_back_to_the_engine_path(self):
        body = handler_body(TURNS, "steer_turn")
        self.assertTrue(body)
        self.assertNotIn("engine_path", body)
        self.assertNotIn("send_bot_message", body)
        # The running-turn table is the only source of "who can be steered" — and of whether the
        # words go into the turn or onto the host's queue. One decision, in `hand_steer`.
        self.assertIn("hub().hand_steer(&st.store, &bot, &turn_id, text.clone())", body)

    def test_reset_and_archive_never_delete_a_transcript_row(self):
        """History is archived, not destroyed — the one promise a reset must not break."""
        self.assertNotIn("DELETE FROM", CONVERSATION)
        self.assertNotIn("remove_harness_message", CONVERSATION)
        self.assertNotIn("forget_bot", CONVERSATION)


class TheStoreCarriesTheConversation(unittest.TestCase):
    def test_the_schema_has_conversations_and_the_two_transcript_columns(self):
        # The ladder moved to 8 when a bot message became a transcript row (`kind`,
        # `bot_from`/`bot_to`/`bot_direction`/`bot_text`/`bot_reply`); 7 was the host's own file
        # store (`host_files`); 6 a room's turn getting a conversation of its own; 5 this host's
        # own rooms; v4 `turn_usage`; v3 the conversations tables this guards. The tables below are
        # still v3's, and they must still be there under whichever version is current.
        self.assertIn("pub(crate) const SCHEMA_VERSION: i32 = 8", STORE)
        self.assertIn("const SCHEMA_V3", STORE)
        schema = block(STORE, "const SCHEMA_V3", '";')
        for token in (
            "CREATE TABLE IF NOT EXISTS conversations",
            "base_context",
            "resume_id",
            "archived_at",
            "ADD COLUMN conversation_id",
            "ADD COLUMN folded",
            "idx_conversations_one_current",
        ):
            with self.subTest(token=token):
                self.assertIn(token, schema)
        # One current conversation per bot is a constraint, not a convention.
        self.assertIn("WHERE archived = 0", schema)

    def test_the_readers_scope_to_the_current_conversation(self):
        """A reset makes the transcript empty without moving a row: the reads join on `archived = 0`."""
        for method in ("harness_page", "harness_total", "harness_unread", "harness_preview"):
            with self.subTest(method=method):
                body = block(STORE, f"pub fn {method}(", "\n    ///")
                self.assertIn("JOIN conversations c", body, f"{method} is not conversation-scoped")
                self.assertIn("c.archived = 0", body)
        # The context a turn is injected with skips what a compaction folded — and comes from the
        # turn's own conversation: `harness_recent` is the chat's wrapper over the explicit form,
        # which a room's turn calls with its own id.
        recent = block(STORE, "pub fn harness_recent_in(", "\n    ///")
        self.assertIn("m.folded = 0", recent)
        self.assertIn("m.conversation_id = ?2", recent)
        wrapper = block(STORE, "pub fn harness_recent(", "\n    ///")
        self.assertIn("harness_recent_in(", wrapper)

    def test_a_fold_marks_rows_rather_than_removing_them(self):
        body = block(STORE, "pub fn conversation_fold(", "\n    ///")
        self.assertIn("UPDATE harness_messages SET folded = 1", body)
        self.assertNotIn("DELETE", body)


class SteerIsHonestAboutWhatAcpCanDo(unittest.TestCase):
    def test_the_capability_exists_and_a_driver_claims_it_only_with_evidence(self):
        self.assertIn("pub session_steer: bool", DRIVERS)
        # `opencode` has never been observed queueing a second prompt, and neither has Codex's
        # adapter, so both say `false` and the route answers 501 rather than dropping a correction.
        # `omp` says `true` because its ACP `initialize` advertises `_meta.steering.supported` —
        # evidence, not optimism. `dsh`'s `acp` profile permits one in-flight prompt per session, so a
        # second is refused rather than queued and it says `false` too. The table test's sample entry
        # stays `false`, which is what a new entry should start as: three drivers, plus that sample.
        self.assertEqual(
            DRIVERS.count("session_steer: false"),
            4,
            "opencode, codex, dsh (all unobserved/refusing) and the table test's sample entry",
        )
        omp = DRIVERS[DRIVERS.index("pub const OMP: Driver = Driver {"):]
        omp = omp[: omp.index("\n};")]
        self.assertIn("session_steer: true", omp)
        self.assertIn("steering", omp, "the entry must say what the evidence was")

    def test_the_route_says_501_with_a_sentence(self):
        # The hand-off (and its 501) is shared with `POST …/messages`, so a send during a turn and
        # an explicit correction answer the same way. Both routes go through it.
        body = TURNS[TURNS.index("async fn take_mid_turn("):]
        self.assertIn("StatusCode::NOT_IMPLEMENTED", body)
        self.assertIn("steer_unsupported", body)
        self.assertIn("not dropped", body)
        self.assertIn("take_mid_turn(&bot, &turn_id, &text, hand)", handler_body(TURNS, "steer_turn"))
        self.assertIn("take_mid_turn(&bot, &running, &text, hand)", handler_body(TURNS, "post_message"))
        # A steer is a second prompt on the live session, not a cancel-and-reprompt, and its own
        # reply is kept: omp answers the interrupted prompt `cancelled` and the correction is the
        # rest of the turn.
        self.assertIn("session_prompt_start", (ROOT / "duned" / "src" / "harness" / "acp.rs").read_text(encoding="utf-8"))
        self.assertIn("session_prompt_start", (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8"))
        self.assertIn("pending_steers", (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8"))

    def test_the_correction_is_written_as_the_owners_own_row(self):
        """The transcript proves it happened: a `user` row, at the turn it corrected."""
        steer_arm = block(TURNS, '"steer" => {', '"agent_closed" =>')
        self.assertIn('"user"', steer_arm)
        self.assertIn("append_harness_message_to", steer_arm)
        self.assertIn("finish_harness_message", steer_arm, "the open segment is closed first")

    def test_a_compaction_reports_what_it_folded_and_what_it_kept(self):
        body = handler_body(CONVERSATION, "compress")
        for token in ('"folded"', '"kept"', '"total"', "conversation_fold", "conversation_set_base_context"):
            with self.subTest(token=token):
                self.assertIn(token, body)
        # The summary is the driver's own turn, and a failed driver must leave the context untouched:
        # the fold happens only after the summary exists.
        self.assertLess(body.index("summarise(&st"), body.index("conversation_fold"))
        self.assertIn("refused(StatusCode::BAD_GATEWAY, \"compress_failed\"", CONVERSATION)


class TheDocsSayWhatEachRouteDoes(unittest.TestCase):
    def test_the_table_names_every_capability_its_route_and_its_effects(self):
        documented = {shape(line) for line in re.findall(r"`[A-Z]+ +(/v1[^`]+)`", DOCS)}
        documented |= {shape(path) for path in re.findall(r"(/v1/[^`\s]+)", DOCS)}
        for path, _verb, _handler in ROUTES:
            with self.subTest(path=path):
                self.assertIn(shape(path), documented, f"{path} is not in the docs table")
        for capability in (
            "session.create",
            "session.title",
            "session.set_hidden",
            "session.archive",
            "session.steer",
            "session.compress",
            "skills.manage",
        ):
            with self.subTest(capability=capability):
                self.assertIn(capability, DOCS)
        # The two columns the owner asked for, by name.
        self.assertIn("What it does to **history**", DOCS)
        self.assertIn("What it does to **context**", DOCS)
        # And the honest steer answer, per driver.
        self.assertIn("501 steer_unsupported", DOCS)


if __name__ == "__main__":
    unittest.main()
