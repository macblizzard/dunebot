"""A bot's soul and memory, on a host that has no engine.

The owner's report was one sentence — *editing soul.md or memory.md in a bot's settings cannot be
saved* — on a containerised `duned` with no engine. The host was fine: `PUT /v1/bots/{bot}/instructions`
answered `200` the whole time. The apps were calling the wrong places:

* the soul sheet saved through `client.configureSoul`, which is `profiles.configure` on the engine's
  socket — a host with no engine has no socket, so the sheet reported a failure over a route that
  would have worked;
* the memory pane read `/v1/bots/{bot}/memory`, the bridge's own store with a stricter name rule
  (a `422` for the names the pane shows), while the bot's real text sat in its instruction
  documents — the pane drew "nothing remembered yet" over a document that had words in it.

Both documents now have a capability in `HostRoute` and one place that decides where a call goes:

* **the soul is the persona** — `GET|PUT /v1/bots/{bot}/instructions` — which is `binding.json`'s own
  field, the text `harness::run_turn_with` prepends to every turn, so a save is what the next turn
  reads;
* **the memory is the `memory` instruction document** — `GET|PUT /v1/bots/{bot}/instructions/memory`
  — with the `user` document beside it, both replayed into the turn's context.

Swift does not build on this box, so these are source guards. They fail on the *old* wiring rather
than only on a regression of this change: a `configureSoul` outside the engine arm, a `/memory` host
route in the table, or a shell that loads the roster's copy instead of the host's text is a red test.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TABLE = ROOT / "Sources" / "DuneKit" / "HostRoute.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
MEMORY_MODEL = ROOT / "Sources" / "DuneKit" / "BotMemory.swift"
CLIENT = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"
GATE = ROOT / "Sources" / "DuneUI" / "HostCommandGate.swift"
SOUL_SHEET = ROOT / "Sources" / "DuneUI" / "BotAdminViews.swift"
MEMORY_SHEET = ROOT / "Sources" / "DuneUI" / "BotMemorySheet.swift"
MEMORY_EDITOR = ROOT / "Sources" / "DuneUI" / "BotMemoryEditor.swift"
MAC_SETTINGS = ROOT / "Apps" / "DuneMac" / "Views" / "MacBotSettingsSheet.swift"
MAC_ROOT = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift"
PHONE_DOOR = ROOT / "Apps" / "DuneMobile" / "Views" / "BotSettingsDoor.swift"
PHONE_CHAT = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
DOC = ROOT / "docs" / "APPS.md"
ROUTING_DOC = ROOT / "docs" / "APP_ROUTING.md"

TABLE_SRC = TABLE.read_text(encoding="utf-8")
MODEL_SRC = MODEL.read_text(encoding="utf-8")
MEMORY_MODEL_SRC = MEMORY_MODEL.read_text(encoding="utf-8")
CLIENT_SRC = CLIENT.read_text(encoding="utf-8")
GATE_SRC = GATE.read_text(encoding="utf-8")
SOUL_SHEET_SRC = SOUL_SHEET.read_text(encoding="utf-8")
SOUL_FIELD_SRC = (ROOT / "Sources" / "DuneKit" / "SoulField.swift").read_text(encoding="utf-8")
MEMORY_SHEET_SRC = MEMORY_SHEET.read_text(encoding="utf-8")
MEMORY_EDITOR_SRC = MEMORY_EDITOR.read_text(encoding="utf-8")
MAC_SETTINGS_SRC = MAC_SETTINGS.read_text(encoding="utf-8")
MAC_ROOT_SRC = MAC_ROOT.read_text(encoding="utf-8")
PHONE_DOOR_SRC = PHONE_DOOR.read_text(encoding="utf-8")
PHONE_CHAT_SRC = PHONE_CHAT.read_text(encoding="utf-8")
DOC_SRC = DOC.read_text(encoding="utf-8")
ROUTING_DOC_SRC = ROUTING_DOC.read_text(encoding="utf-8")

INSTRUCTIONS_SRC = (ROOT / "duned" / "src" / "instructions.rs").read_text(encoding="utf-8")
HARNESS_SRC = (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
HARNESS_TURN_SRC = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
ROUTER_SRC = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")

#: The two routes both documents live behind, spelled the way the daemon spells them.
INSTRUCTIONS_ROUTE = "GET|PUT /v1/bots/{bot}/instructions"
INSTRUCTION_ROUTE = "GET|PUT /v1/bots/{bot}/instructions/{name}"

#: The arms of the one decision function, in the order they appear in a `switch`.
ARMS = ("case .host:", "case .engine:", "case .unavailable:", "default:")


def strip_comments(source: str) -> str:
    """Source without comments — every check here counts *code*, and the comments quote the old
    wiring while explaining why it went."""
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def func_body(source: str, signature: str) -> str:
    """One function's body: from its signature to the closing brace at its own indent.

    Fails by name when the signature is gone, so a renamed or deleted function is a red test rather
    than a silently empty string that every `assertIn` below would also fail on with a worse message.
    """
    if signature not in source:
        raise AssertionError(f"`{signature}` is not in {source[:0]}the source any more")
    return source.split(signature, 1)[1].split("\n    }", 1)[0]


def switch_arm(body: str, name: str) -> str:
    """The text of `case .<name>:` up to the next arm (or the end of the switch)."""
    marker = f"case .{name}:"
    if marker not in body:
        raise AssertionError(f"no `{marker}` arm in:\n{body}")
    tail = body.split(marker, 1)[1]
    cut = len(tail)
    for stop in ARMS:
        if stop in tail:
            cut = min(cut, tail.index(stop))
    return tail[:cut]


def enum_cases() -> list[str]:
    """The capability cases declared in `public enum HostRoute`."""
    declared = strip_comments(TABLE_SRC).split("public enum HostRoute: String, CaseIterable", 1)[1]
    declared = declared.split("\n}", 1)[0]
    cases: list[str] = []
    for line in declared.splitlines():
        line = line.strip()
        if not line.startswith("case "):
            continue
        for part in line[len("case "):].split(","):
            name = part.strip().split("(")[0].strip()
            if name.isidentifier():
                cases.append(name)
    return cases


def table_arm(property_name: str, case: str) -> str:
    """The expression one case returns from a computed property of the table.

    A pattern list may span lines (`case .a, .b,\n     .c:`), which is how `support` is written for
    the capabilities that share a state — a reader that only looked at lines starting with `case `
    would miss half the table.
    """
    body = func_body(strip_comments(TABLE_SRC), f"var {property_name}")
    pending: list[str] = []
    for line in body.splitlines():
        stripped = line.strip()
        if stripped.startswith("case "):
            head = stripped[len("case "):].split(":")[0]
            pending = [part.strip().lstrip(".") for part in head.split(",") if part.strip()]
            if ":" in stripped and case in pending:
                return re.sub(r"^return\s+", "", stripped.split(":", 1)[1].strip())
            continue
        if pending and stripped.startswith(".") and ":" not in stripped:
            pending += [part.strip().lstrip(".") for part in stripped.split(",") if part.strip()]
            continue
        match = re.match(r"return\s+(.+)$", stripped)
        if match and pending:
            if case in pending:
                return match.group(1).strip()
            pending = []
    raise AssertionError(f"`{property_name}` has no arm for `{case}`")


HOST: str = "host"
ENGINE: str = "engine"
UNAVAILABLE: str = "unavailable"


class SoulReadsThePersona(unittest.TestCase):
    """`soul(for:)` — the host's persona, or the engine's profile, never a third copy."""

    def test_soul_reads_the_persona_route(self) -> None:
        body = func_body(MODEL_SRC, "public func soul(for profile: BotID) async throws -> String")
        # The decision is the table's, by name: a capability, not a guess about the host.
        self.assertIn("switch path(for: .botSoul, bot: profile)", body)
        host = switch_arm(body, HOST)
        self.assertIn("getInstructions(bot: profile)", host,
                      "the soul is read from the instructions resource")
        self.assertIn(".persona.text", host,
                      "the persona is the document the soul lives in — not a `soul` document")
        self.assertNotIn("soul", host.split(".persona")[1] if ".persona" in host else "",
                         "the host has no separate soul store; the persona is the soul")

    def test_an_engine_bot_still_reads_its_profile(self) -> None:
        body = func_body(MODEL_SRC, "public func soul(for profile: BotID) async throws -> String")
        # The engine's soul is its profile's, read through `describeBot` so there is one path.
        self.assertIn("describeBot(profile).soul", switch_arm(body, ENGINE))

    def test_soul_writes_the_persona_route(self) -> None:
        body = func_body(MODEL_SRC, "public func saveSoul(_ text: String, for profile: BotID)")
        self.assertIn("switch path(for: .botSoul, bot: profile)", body)
        host = switch_arm(body, HOST)
        self.assertIn("putInstructions(bot: profile, name: nil", host,
                      "`name: nil` is the persona on `PUT /v1/bots/{bot}/instructions`")
        # The write answers with the host's text, and the roster is re-read so a cached row cannot
        # keep showing the soul the sheet just replaced.
        self.assertIn("await loadBots()", host)
        self.assertIn("return document.text", host,
                      "the sheet draws what the host stored, trimmed and all")

    def test_the_table_names_the_persona_route_for_the_soul(self) -> None:
        self.assertEqual(table_arm("hostRoute", "botSoul").strip('"'), INSTRUCTIONS_ROUTE)
        self.assertEqual(table_arm("engineRPC", "botSoul"), ".profilesConfigure")
        self.assertEqual(table_arm("support", "botSoul"), ".host")


class MemoryIsTheMemoryDocument(unittest.TestCase):
    """A bot's memory pane, over the document the host actually replays into a turn."""

    def test_memory_reads_the_memory_document(self) -> None:
        body = func_body(MODEL_SRC, "public func memory(for profile: BotID) async throws -> BotMemory")
        self.assertIn("switch path(for: .botMemory, bot: profile)", body)
        host = switch_arm(body, HOST)
        self.assertIn("hostInstructions(for: profile)", host)
        self.assertIn("Self.memoryName", host)
        self.assertIn("Self.userMemoryName", host)
        # The pane's two rows are the two documents, named by slug — what the route stores and what
        # a save sends back.
        self.assertIn('public static let memoryName = "memory"', MODEL_SRC)
        self.assertIn('public static let userMemoryName = "user"', MODEL_SRC)

    def test_one_document_is_read_from_the_instruction_route(self) -> None:
        body = func_body(MODEL_SRC, "public func memoryDocument(named name: String, for profile: BotID)")
        self.assertIn("switch path(for: .botMemory, bot: profile)", body)
        host = switch_arm(body, HOST)
        self.assertIn("getInstructions(bot: profile, name: name)", host)
        # A document nobody has written is a `404` on this route, and that is the ordinary state of
        # a new bot: the editor opens empty instead of reporting a fault.
        self.assertIn("status == 404", host)
        self.assertIn("emptyMemoryDocument(named: name)", host)

    def test_memory_writes_the_memory_document(self) -> None:
        body = func_body(MODEL_SRC, "public func saveMemoryDocument(_ text: String, named name: String")
        self.assertIn("switch path(for: .botMemory, bot: profile)", body)
        host = switch_arm(body, HOST)
        self.assertIn("putInstructions(bot: profile, name: name, text: text)", host)
        # The pane draws what the host stored — count, size, edited time — not what was typed.
        self.assertIn("return Self.memoryDocument(saved, named: name)", host)

    def test_the_table_names_the_document_route_for_the_memory(self) -> None:
        self.assertEqual(table_arm("hostRoute", "botMemory").strip('"'), INSTRUCTION_ROUTE)
        self.assertEqual(table_arm("engineRPC", "botMemory"), "nil",
                         "memory was never an RPC; it is a route on both kinds of host")
        self.assertEqual(table_arm("support", "botMemory"), ".host")

    def test_the_bridge_memory_store_is_not_what_the_apps_read(self) -> None:
        # `/v1/bots/{bot}/memory` answered 422 for the names these panes show while the bot's own
        # text sat in its documents. No capability may point there again.
        self.assertNotIn("/v1/bots/{bot}/memory", strip_comments(TABLE_SRC))
        self.assertNotIn("memoryRead", strip_comments(TABLE_SRC))
        self.assertNotIn("memoryWrite", strip_comments(TABLE_SRC))
        # The English `/memory` verb is the same capability, not a second one.
        self.assertIn("case .memory:\n            // One capability", GATE_SRC)
        self.assertIn("return [.botMemory]", GATE_SRC)

    def test_an_engine_bot_keeps_the_bridge_routes(self) -> None:
        read = func_body(MODEL_SRC, "public func memory(for profile: BotID) async throws -> BotMemory")
        self.assertIn("client.memory(profile)", switch_arm(read, ENGINE))
        write = func_body(MODEL_SRC, "public func saveMemoryDocument(_ text: String, named name: String")
        self.assertIn("client.saveMemoryDocument(text, name: name, for: profile)",
                      switch_arm(write, ENGINE))


class NoEngineRPCOnAnEngineFreeHost(unittest.TestCase):
    """`path(for:)` decides host vs engine, and the engine arm is the only place an RPC is asked for."""

    def test_the_decision_function_sends_host_capabilities_to_the_route(self) -> None:
        decision = func_body(strip_comments(TABLE_SRC), "func path(on engine: HostKind")
        self.assertIn("if engineServed, let rpc = engineRPC { return .engine(rpc) }", decision)
        self.assertIn("return .host(route)", decision)
        # An engine-free host is `engineServed == false` by construction
        # (`AppModel.engineServes` returns false when the engine is absent), so every `host`
        # capability takes the route there — the branch above cannot be reached.
        serves = func_body(strip_comments(MODEL_SRC), "private func engineServes(")
        self.assertIn("guard enginePresence != .absent else { return false }", serves)
        self.assertIn("return !harnessOwns(bot)", serves)

    def test_configure_soul_is_only_in_the_engine_arm(self) -> None:
        self.assertEqual(MODEL_SRC.count("client.configureSoul("), 1,
                         "one soul write, in one place")
        body = func_body(MODEL_SRC, "public func saveSoul(_ text: String, for profile: BotID)")
        self.assertIn("client.configureSoul(profile: profile, soul: text)", switch_arm(body, ENGINE))
        self.assertNotIn("configureSoul", switch_arm(body, HOST))

    def test_the_memory_reads_and_writes_are_only_in_the_engine_arm(self) -> None:
        for call, signature in (("client.memory(", "public func memory(for profile: BotID)"),
                                ("client.memoryDocument(",
                                 "public func memoryDocument(named name: String, for profile: BotID)"),
                                ("client.saveMemoryDocument(",
                                 "public func saveMemoryDocument(_ text: String, named name: String")):
            with self.subTest(call=call):
                self.assertEqual(MODEL_SRC.count(call), 1, f"{call} is in one place")
                body = func_body(MODEL_SRC, signature)
                self.assertIn(call, switch_arm(body, ENGINE))
                self.assertNotIn(call, switch_arm(body, HOST))

    def test_no_call_site_spells_an_rpc(self) -> None:
        self.assertEqual(re.findall(r'perform(?:\w*\(\s*|Read\(\s*)"', strip_comments(MODEL_SRC)), [],
                         "the model asks a route; only the adapter performs")

    def test_a_host_without_a_route_says_so_instead_of_dialling(self) -> None:
        for signature in ("public func soul(for profile: BotID)",
                          "public func saveSoul(_ text: String, for profile: BotID)",
                          "public func memory(for profile: BotID)",
                          "public func memoryDocument(named name: String, for profile: BotID)",
                          "public func saveMemoryDocument(_ text: String, named name: String"):
            with self.subTest(signature=signature):
                body = func_body(MODEL_SRC, signature)
                self.assertIn("case .unavailable:", body,
                              "every arm of the decision is answered, including the refusal")
                self.assertIn("HostRouteRefusal(", switch_arm(body, UNAVAILABLE))


class TheRouterTableDeclaresBothCapabilities(unittest.TestCase):
    def test_the_table_declares_them(self) -> None:
        cases = enum_cases()
        for case in ("botSoul", "botMemory"):
            self.assertIn(case, cases, f"`{case}` is not a capability in HostRoute")

    def test_they_are_user_controls(self) -> None:
        for case in ("botSoul", "botMemory"):
            self.assertEqual(table_arm("isUserControl", case), "true",
                             f"`{case}` is a control a person presses")

    def test_the_daemon_really_serves_the_two_routes(self) -> None:
        # `duned/src/main.rs` is the authority for the strings the table claims.
        # The router spells the bot `{profile}`; the table spells it `{bot}`.
        for fragment in ('"/v1/bots/{profile}/instructions"', '"/v1/bots/{profile}/instructions/{name}"'):
            self.assertIn(fragment, ROUTER_SRC, f"the router does not serve {fragment}")
        self.assertEqual(ROUTER_SRC.count('"/v1/bots/{profile}/instructions"'), 1)
        self.assertEqual(ROUTER_SRC.count('"/v1/bots/{profile}/instructions/{name}"'), 1)
        # Both verbs on one mount, which is what `GET|PUT` in the table means.
        self.assertIn("get(instructions::list).put(instructions::put_persona),", ROUTER_SRC)
        self.assertIn("get(instructions::get_one).put(instructions::put_one),", ROUTER_SRC)

    def test_the_names_the_apps_show_are_accepted(self) -> None:
        # `memory.md` and `soul.md` are what the sheets print; the route takes both spellings.
        self.assertIn('name.strip_suffix(".md")', INSTRUCTIONS_SRC)
        self.assertIn("fn slug(", INSTRUCTIONS_SRC)
        # The client's builder is one string with a tail, so the route is not spelled twice.
        self.assertIn('tail: ["instructions"]', CLIENT_SRC)
        self.assertIn('tail: ["instructions", name]', CLIENT_SRC)

    def test_both_the_table_and_the_docs_are_updated(self) -> None:
        self.assertIn("| `botSoul` |", ROUTING_DOC_SRC)
        self.assertIn("| `botMemory` |", ROUTING_DOC_SRC)
        self.assertIn("A bot's soul is that persona, and its memory is one of those documents",
                      ROUTING_DOC_SRC)


class ASavedSoulIsWhatTheNextTurnReads(unittest.TestCase):
    """The end-to-end promise, at the three places it would break.

    The app writes the persona; the host stores it in the binding; the turn reads the binding. Each
    of the three is a source fact on this box, because the Swift half does not build here.
    """

    def test_the_host_stores_a_persona_write_in_the_binding(self) -> None:
        # Read out of the handler's whole region: a Rust function's body has braces in `format!`s,
        # so the reader here is "the four lines that decide what a persona write stores", not a
        # brace-matched body.
        for line in ("current.persona = if text.is_empty() { None } else { Some(text) };",
                     "binding::write(&st.home, &bot, &current)",
                     # What the sheet then draws: the host's own value, trimmed — which is why the
                     # save answers with the document rather than with the text that was sent.
                     "let text = body.text.trim().to_string();"):
            self.assertIn(line, INSTRUCTIONS_SRC)
        self.assertLess(INSTRUCTIONS_SRC.index("let text = body.text.trim().to_string();"),
                        INSTRUCTIONS_SRC.index("binding::write(&st.home, &bot, &current)"),
                        "the persona is stored trimmed, so the editor must draw the host's copy")

    def test_a_turn_loads_the_binding_every_time(self) -> None:
        # Not a cached copy: `binding::load` runs at the top of the turn, so a save before a send is
        # a save the send sees.
        turn = func_body(HARNESS_TURN_SRC, "let bound = match binding::load(&st.home, &bot)")
        self.assertNotIn("binding::load", turn, "one load per turn, not a second cached read")
        self.assertIn("binding::load(&st.home, &bot)", HARNESS_TURN_SRC)
        # And the persona the loaded binding carries is what the agent is told.
        self.assertIn("let persona = bot.binding.persona.as_deref()", HARNESS_SRC)

    def test_the_apps_write_the_persona_and_not_a_soul_document(self) -> None:
        body = func_body(MODEL_SRC, "public func saveSoul(_ text: String, for profile: BotID)")
        host = switch_arm(body, HOST)
        self.assertIn("name: nil", host)
        self.assertNotIn('name: "soul"', host,
                         "a `soul` document is not what a turn reads as the bot's soul")
        # The document route's persona name is the same write, which is what makes the two doors
        # agree (`PUT …/instructions/persona` delegates to `put_persona`).
        self.assertIn("if name == PERSONA {", INSTRUCTIONS_SRC)
        self.assertIn("return put_persona(State(st), headers, Path(bot), Json(body)).await;",
                      INSTRUCTIONS_SRC)


class TheEditorsShowWhatTheHostHolds(unittest.TestCase):
    def test_the_soul_sheet_draws_the_hosts_answer_after_a_save(self) -> None:
        # One save per document whose text differs from the host's, and the editor adopts what the
        # route stored — the persona first, then the soul — so "saved" is something on screen, not
        # something to reopen the pane to check.
        body = func_body(SOUL_SHEET_SRC, "private func commit() async")
        self.assertIn("for field in listing where drafts[field.id] != originals[field.id]", body)
        self.assertIn("let stored = try await field.save(drafts[field.id] ?? \"\")", body)
        self.assertIn("drafts[field.id] = stored", body)
        self.assertIn("originals[field.id] = stored", body)
        self.assertNotIn("dismiss()", body, "a save no longer closes the pane before it shows the result")
        self.assertIn("save: @escaping (String) async throws -> String", SOUL_FIELD_SRC)
        # A refusal is the host's sentence, unchanged — and it stops the remaining fields rather than
        # claiming a save the host did not take.
        self.assertIn("failure = error.localizedDescription", body)

    def test_the_soul_sheet_reads_the_host_when_it_opens(self) -> None:
        self.assertIn("private func readFresh() async", SOUL_SHEET_SRC)
        self.assertIn("listing = try await fields()", SOUL_SHEET_SRC)
        body = func_body(SOUL_SHEET_SRC, "private func readFresh() async")
        # Each field is read from its own route, and one failing does not blank the other.
        self.assertIn("let loaded = try await field.load()", body)
        self.assertIn("drafts[field.id] = loaded", body)
        self.assertIn("originals[field.id] = loaded", body)

    def test_a_memory_refusal_is_not_paraphrased(self) -> None:
        body = func_body(MEMORY_MODEL_SRC, "public static func sentence(_ error: Error) -> String")
        self.assertIn("if let refused = error as? BotEventsError { return refused.message }", body)
        self.assertIn("if let refusal = error as? HostRouteRefusal { return refusal.message }", body)
        # And the memory editor draws the host's answer to a save, like the soul sheet does.
        editor = func_body(MEMORY_EDITOR_SRC, "    private func write() async")
        self.assertIn("let saved = try await save(current.name, text)", editor)
        self.assertIn("text = saved.text", editor)

    def test_the_memory_pane_opens_a_document_that_does_not_exist_yet(self) -> None:
        # The route 404s a document nobody has written; the pane must open it empty, with the
        # route's own ceiling, rather than as an error.
        self.assertIn("limit: MemoryBudget.instructionMaxBytes", MODEL_SRC)
        self.assertEqual(MEMORY_MODEL_SRC.count("instructionMaxBytes = 64 * 1024"), 1)


class ThePhoneAndTheMacDoTheSameThing(unittest.TestCase):
    """Same two closures on both shells: the model's, and nothing a shell decides on its own."""

    def test_both_shells_read_the_soul_the_same_way(self) -> None:
        # The shells ask for the pane's fields, not for a route: `AppModel.soulFields` is where the
        # persona (`saveSoul`, `PUT …/instructions` with no name) and the `soul` document
        # (`PUT …/instructions/soul`) are wired, once, for all four doors.
        for name, source in (("MacBotSettingsSheet", MAC_SETTINGS_SRC),
                             ("WorkspaceRoot", MAC_ROOT_SRC),
                             ("BotSettingsDoor", PHONE_DOOR_SRC),
                             ("ConversationScreen", PHONE_CHAT_SRC)):
            with self.subTest(shell=name):
                self.assertIn("SoulEditorSheet(", source)
                self.assertIn("soulFields(for: bot.id)", source)
        fields = func_body(MODEL_SRC, "public func soulFields(for bot: BotID) async -> [SoulField]")
        self.assertIn("load: { try await self.soul(for: bot) }", fields)
        self.assertIn("save: { try await self.saveSoul($0, for: bot) }", fields)
        self.assertIn('name: "soul"', fields)

    def test_both_shells_build_the_memory_pane_from_the_model(self) -> None:
        for name, source in (("MacBotSettingsSheet", MAC_SETTINGS_SRC),
                             ("BotSettingsDoor", PHONE_DOOR_SRC),
                             ("ConversationScreen", PHONE_CHAT_SRC)):
            with self.subTest(shell=name):
                self.assertIn("BotMemoryAccess(", source)
                self.assertIn("model.memory(for: bot.id)", source)
                self.assertIn("model.memoryDocument(named: name, for: bot.id)", source)
                self.assertIn("model.saveMemoryDocument(text, named: name, for: bot.id)", source)

    def test_no_shell_reaches_a_route_of_its_own(self) -> None:
        for name, source in (("MacBotSettingsSheet", MAC_SETTINGS_SRC),
                             ("WorkspaceRoot", MAC_ROOT_SRC),
                             ("BotSettingsDoor", PHONE_DOOR_SRC),
                             ("ConversationScreen", PHONE_CHAT_SRC),
                             ("BotMemorySheet", MEMORY_SHEET_SRC)):
            with self.subTest(shell=name):
                code = strip_comments(source)
                self.assertNotIn("configureSoul", code)
                self.assertNotIn("/v1/bots/", code, f"{name} spells a route instead of asking the model")

    def test_the_docs_say_which_store_each_control_edits(self) -> None:
        # The persona and the `soul` document are two stores on one host, so the document says which
        # route each field of the Soul pane writes rather than calling them one thing.
        self.assertIn("Persona is the binding, soul is a document, memory is two documents", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/instructions", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/instructions/soul", DOC_SRC)
        self.assertIn("/v1/bots/{bot}/instructions/memory", DOC_SRC)


if __name__ == "__main__":
    unittest.main()
