"""The whole wire surface, enumerated — and nothing on it that the table does not know.

`HostRoute` said which *routes* existed, and `Tests/test_engine_routes.py` keeps the wire names in
one file and the adapter as the only caller. What it did not say is **which typed helper may dial**,
so a helper could sit outside the table and keep calling the engine: `configureSoul` was one, and the
owner hit it as *editing soul.md cannot be saved* on a host with no engine — the sheet's save went to
`profiles.configure` on a socket that was not there, over a route that answered `200`.

This file is the other half of the inventory, in both directions and over the whole client:

* **engine methods** — every method in `GatewayClientActor` that performs an RPC must be declared in
  `HostRoute.engineMethods` with the capability whose `engineRPCs` contains the wire name it sends.
  A new helper is a red test; a capability nobody calls is a red test;
* **reachability** — an engine method may be called from `AppModel` only inside a function that names
  its capability (`path(for:)`, `hostPath(for:)`, `requireRoute`, `isEnginePath`, `requireEngineRoute`),
  so the table decides before the socket is dialled and no file outside the model calls one at all;
* **bridge methods** — every `sessionPointer.*` helper is listed with the capability it serves or with
  a stated reason it has no engine twin. Those are the daemon's own HTTP routes; the guard proves none
  of them performs an RPC, so none can take an engine path by mistake;
* **every declared wire name belongs to a capability** — `profiles.describe`, `model.options`, `ping`,
  `session.active_list` and `session.events.since` were declared and unreachable from the table, which
  is how four features dialled the engine with no capability to answer for them.

Swift does not build on this box, so these read the sources.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TABLE = ROOT / "Sources" / "DuneKit" / "HostRoute.swift"
ACTOR = ROOT / "Sources" / "DuneKit" / "GatewayClientActor.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
CLIENT = ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift"

TABLE_SRC = TABLE.read_text(encoding="utf-8")
ACTOR_SRC = ACTOR.read_text(encoding="utf-8")
MODEL_SRC = MODEL.read_text(encoding="utf-8")
CLIENT_SRC = CLIENT.read_text(encoding="utf-8")

#: The transport's own senders: they take the RPC as a parameter, so they carry no capability of
#: their own. Everything they send is a token some capability declares.
SENDERS = {"perform", "performRead"}

#: Files that *implement* the transport rather than use it. A protocol conformance has to spell every
#: method; it is not a call site.
TRANSPORT_FILES = {
    "GatewayClientActor.swift",
    "GatewayClient.swift",
    "EndlessSessionPointer.swift",
    "UnpairedGatewayClient.swift",
    "PreviewFixture.swift",
    "GatewayEventDecoder.swift",
}

#: The bridge's HTTP helpers, and the capability each serves. `None` means "no engine twin" — the
#: route exists on `duned` and nowhere else, so there is no second path for it to take by mistake.
#:
#: The reason for the `None` group, once: these are the daemon's own resources — a room, a vault, a
#: provider login, a category, a routine, a backup, a push address, a reaction row. The engine has no
#: method for any of them (the bridge's `sessionPointer` is an HTTP client), so unlike the memory
#: pane — which *did* have a second store and pointed at the wrong one — there is nothing here that
#: can silently become an engine call. They are listed so the inventory is closed: a bridge helper
#: added **in the same commit** must add its row here, and a helper without one is a red test.
BRIDGE_METHODS: dict[str, str | None] = {
    # A capability of the table, served over HTTP on every host.
    "memory": "botMemory",
    "memoryDocument": "botMemory",
    "saveMemoryDocument": "botMemory",
    "deleteBot": "botDelete",
    "createBot": "botCreate",
    "editBot": "botEdit",
    # The model catalogue and the usage totals are the host's own reads: `model.options` is the
    # engine's catalogue and has no usage at all, so neither has an engine twin.
    "hostModelCatalogue": None,
    "botUsage": None,
    # `GET /v1/bots/{bot}` — the bot's own binding (model + driver). The route the Model sheet
    # saves through; no engine twin, and the answer the pill reads first.
    "botBinding": None,
    # No engine twin.
    "answerCredentialCard": None,
    "approvalSettings": None,
    "askBot": None,
    "botCategories": None,
    "botDefaults": None,
    # The host's own file store (`duned/src/files.rs`, `docs/FILES.md`). No engine twin: bytes on
    # the data volume, with a signed link minted for the origin that asked.
    "hostFiles": None,
    "deleteHostFile": None,
    "botPreviews": None,
    "botTransfers": None,
    "cancelCredentialCard": None,
    "card": None,
    "connectIntegration": None,
    "connectIntegrationWithKey": None,
    "createBotCategory": None,
    "createCredentialCard": None,
    "createRoom": None,
    "createRoutine": None,
    # The host's own routine store (`duned/src/routines_host.rs`): the capability's own routes. The
    # three above are the per-bot proxy's spellings, kept as the fallback.
    "routinesOnHost": "routines",
    "createRoutineOnHost": "routines",
    "setRoutinePausedOnHost": "routines",
    "deleteRoutine": "routines",
    "runRoutine": "routines",
    "credentialCards": None,
    "deleteBotCategory": None,
    "deleteMessages": None,
    "deleteVaultItem": None,
    "disabledBots": None,
    "disbandRoom": None,
    "disconnectIntegration": None,
    "editVaultItem": None,
    "exportBackup": None,
    "exportBackupZip": None,
    "importBackup": None,
    "importPrompt": None,
    "integrationKey": None,
    "integrationKeyFields": None,
    "integrations": None,
    "setIntegrationKey": None,
    "deleteIntegrationKey": None,
    "modelSettings": None,
    "notes": None,
    # `POST /v1/bots/{profile}/prewarm` — the daemon opens its own harness child and ACP session
    # early. Nothing on the engine answers to it: an engine bot has no child to warm, and the route
    # answers 404 for one. No engine twin, by construction.
    "prewarmBot": None,
    "publishSharedSessionID": None,
    "reactions": None,
    "registerPushRelay": None,
    "renameBotCategory": None,
    "renameIntegration": None,
    "renameRoom": None,
    "reorderBotCategories": None,
    "reportPresence": None,
    "restoreBackup": None,
    "roomPage": None,
    "rooms": None,
    "routines": None,
    "saveNotes": None,
    "searchTranscripts": None,
    "sendRoomMessage": None,
    "sendTestPush": None,
    "setApprovalMode": None,
    "setBotCategory": None,
    "setBotEnabled": None,
    "setDefaultSoul": None,
    "setModelSettings": None,
    "setReaction": None,
    "setRoutinePaused": None,
    "sharedSessionID": None,
    "truncateMessages": None,
    "uploadPushIcon": None,
    "vaultItems": None,
}


def strip_comments(source: str) -> str:
    """Source without comments: every check here counts *code*, and the comments name the helpers."""
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


CODE = strip_comments(ACTOR_SRC)
LINES = CODE.splitlines()


def declarations() -> list[tuple[int, str]]:
    """`(line index, method name)` for every method in the actor, in source order."""
    found = []
    for index, line in enumerate(LINES):
        match = re.match(
            r"^    (?:@\w+\s+)?(?:public |private |internal )?(?:static )?func (\w+)", line)
        if match:
            found.append((index, match.group(1)))
    return found


def body(index: int) -> str:
    """One method's text, brace-matched from its declaration.

    Brace depth rather than "the next line that is four spaces and a brace": a signature may run over
    two lines and a body may open with a `guard` whose closure closes at that indent, which is how a
    naive reader loses half a method and misses the `perform` inside it.
    """
    text: list[str] = []
    depth = 0
    opened = False
    for line in LINES[index:]:
        text.append(line)
        for character in line:
            if character == "{":
                depth += 1
                opened = True
            elif character == "}":
                depth -= 1
        if opened and depth <= 0:
            break
    return "\n".join(text)


def declared_tokens() -> dict[str, str]:
    """token → wire name, from `static let <token> = EngineRPC("<name>")`."""
    return dict(re.findall(r"static let (\w+) = EngineRPC\(\"([a-z_.]+)\"\)",
                           strip_comments(TABLE_SRC)))


def engine_surface() -> dict[str, set[str]]:
    """method → the wire-name tokens it sends, for every actor method that performs one."""
    names = list(declared_tokens())
    surface: dict[str, set[str]] = {}
    for index, name in declarations():
        text = body(index)
        if name in SENDERS or not re.search(r"perform(?:Read)?\(", text):
            continue
        tokens = {token for token in names
                  if re.search(r"(?:EngineRPC\.|(?<![\w])\.)" + token + r"\b", text)}
        surface.setdefault(name, set()).update(tokens)
    return surface


def declared_engine_methods() -> dict[str, str]:
    """method → capability, out of `HostRoute.engineMethods`."""
    block = strip_comments(TABLE_SRC).split("static let engineMethods: [String: HostRoute] = [", 1)
    assert len(block) == 2, "the table has no `engineMethods` inventory"
    rows = block[1].split("\n    ]", 1)[0]
    return dict(re.findall(r'"(\w+)": \.(\w+)', rows))


def enum_cases() -> list[str]:
    declared = strip_comments(TABLE_SRC).split("public enum HostRoute: String, CaseIterable", 1)[1]
    declared = declared.split("\n}", 1)[0]
    cases: list[str] = []
    for line in declared.splitlines():
        line = line.strip()
        if not line.startswith("case "):
            continue
        cases += [part.strip().split("(")[0].strip()
                  for part in line[len("case "):].split(",") if part.strip()]
    return cases


def engine_rpcs(case: str) -> set[str]:
    """The wire-name tokens one capability declares in `engineRPCs`."""
    table = strip_comments(TABLE_SRC)
    body_text = table.split("var engineRPCs: [EngineRPC] {", 1)[1].split("\n    }", 1)[0]
    # Arms that name this case explicitly, plus the shared/default arm's `engineRPC`.
    tokens: set[str] = set()
    arm = None
    for line in body_text.splitlines():
        stripped = line.strip()
        if stripped.startswith("case ") and ":" in stripped:
            head = stripped[len("case "):].split(":")[0]
            names = [part.strip().lstrip(".") for part in head.split(",") if part.strip()]
            arm = stripped.split(":", 1)[1].strip()
            if case in names:
                tokens |= set(re.findall(r"\.(\w+)", arm))
        elif stripped.startswith("default:") and arm is None:
            arm = stripped
    if not tokens:
        # The `default:` arm maps the single `engineRPC` of the case.
        single = re.search(rf"case \.{case}: return \.(\w+)",
                           table.split("var engineRPC: EngineRPC? {", 1)[1].split("\n    }", 1)[0])
        if single:
            tokens.add(single.group(1))
    return tokens


class TheEngineSurfaceIsTheTables(unittest.TestCase):
    def test_every_engine_method_names_a_capability(self) -> None:
        surface = engine_surface()
        declared = declared_engine_methods()
        self.assertEqual(sorted(set(surface) - set(declared)), [],
                         "an engine method with no capability — this is the `configureSoul` hole")
        self.assertEqual(sorted(set(declared) - set(surface)), [],
                         "a capability method nothing sends — the inventory would be lying")

    def test_each_method_speaks_the_wire_names_of_its_capability(self) -> None:
        surface = engine_surface()
        declared = declared_engine_methods()
        for method, capability in sorted(declared.items()):
            with self.subTest(method=method):
                self.assertIn(method, surface)
                owned = engine_rpcs(capability)
                self.assertEqual(sorted(surface[method] - owned), [],
                                 f"`{method}` sends a wire name `{capability}` does not declare")

    def test_a_capability_with_an_engine_path_has_a_method(self) -> None:
        # The other direction: a capability that speaks a wire name must be reachable, or it is a
        # route the table claims and nothing uses.
        declared = declared_engine_methods()
        used = set(declared.values())
        cases = enum_cases()
        table = strip_comments(TABLE_SRC)
        single = table.split("var engineRPC: EngineRPC? {", 1)[1].split("\n    }", 1)[0]
        for case in cases:
            if case in used:
                continue
            # `nil` in `engineRPC` and not in `engineRPCs`: an HTTP-only capability, which is the
            # `BRIDGE_ONLY` set in `test_engine_routes.py`. The arm may list several cases
            # (`case .providers, .credentials: return nil`), so the pattern is the whole arm.
            if re.search(rf"case [^\n]*\.{case}[^\n]*: return nil", single):
                continue
            with self.subTest(case=case):
                self.assertIn(case, used, f"`{case}` declares an engine path nobody takes")

    def test_every_declared_wire_name_is_owned(self) -> None:
        # Five names were declared and owned by nothing: `profiles.describe`, `model.options`,
        # `ping`, `session.active_list`, `session.events.since`. Each was a feature dialling the
        # engine with no capability to answer for it.
        owned: set[str] = set()
        for capability in set(declared_engine_methods().values()):
            owned |= engine_rpcs(capability)
        unowned = sorted(set(declared_tokens()) - owned)
        self.assertEqual(unowned, [], f"these wire names belong to no capability: {unowned}")


class NoEngineCallSiteForgetsItsCapability(unittest.TestCase):
    """An engine method is reached through the table or not at all."""

    FRAGMENTS = ("path(for: .{c}", "hostPath(for: .{c}", "requireRoute(.{c}",
                 "isEnginePath(.{c}", "requireEngineRoute(.{c}")

    def test_only_the_model_calls_an_engine_method(self) -> None:
        methods = sorted(declared_engine_methods())
        offenders: list[str] = []
        for path in list((ROOT / "Sources").rglob("*.swift")) + list((ROOT / "Apps").rglob("*.swift")):
            if path.name in TRANSPORT_FILES:
                continue
            code = strip_comments(path.read_text(encoding="utf-8"))
            for method in methods:
                if re.search(r"client\." + method + r"\(", code):
                    offenders.append(f"{path.relative_to(ROOT)}: client.{method}")
        # What the model itself calls: some engine methods are only used inside the transport
        # (`advertiseCapabilities`, `keepaliveTick`, the event replay), and those have no call site
        # outside it to forbid.
        model_code = strip_comments(MODEL_SRC)
        called = [m for m in methods if re.search(r"client\." + m + r"\(", model_code)]
        self.assertEqual(sorted(set(offenders)),
                         [f"Sources/DuneAppKit/AppModel.swift: client.{m}" for m in called],
                         "the model is the one door to the socket")

    def test_every_call_site_names_the_capability(self) -> None:
        declared = declared_engine_methods()
        lines = MODEL_SRC.splitlines()
        stop = next((index for index, line in enumerate(lines)
                     if "PreviewGatewayClient" in line and ("class" in line or "struct" in line)),
                    len(lines))
        found = declarations_of(lines)
        seen = 0
        for index, line in enumerate(lines[:stop]):
            for method, capability in declared.items():
                if not re.search(r"client\." + method + r"\(", line):
                    continue
                seen += 1
                enclosing = enclosing_body(lines, found, index)
                with self.subTest(method=method, line=index + 1, capability=capability):
                    # A guard that finds nothing would pass over an empty file.
                    self.assertGreater(seen, 0)
                    self.assertIsNotNone(enclosing, f"line {index + 1} is in no function")
                    self.assertTrue(
                        any(fragment.format(c=capability) in enclosing for fragment in self.FRAGMENTS),
                        f"line {index + 1} calls `{method}` without naming `{capability}`")

        # The model makes dozens of engine calls; a guard that found none would be vacuous.
        self.assertGreaterEqual(seen, 20, "the scan found almost no engine call sites")

    def test_each_wire_name_is_declared_once(self) -> None:
        # Two `EngineRPC("...")` literals for one name would be two tokens for one wire method, and
        # the adapter's `readsExpire`/dedupe tables compare tokens by value.
        names = list(declared_tokens().values())
        self.assertEqual(len(names), len(set(names)), "a wire name is declared twice")


def declarations_of(lines: list[str]) -> list[tuple[int, str]]:
    """`(line index, method name)` for the model's own methods, at the type-member indent."""
    found = []
    for index, line in enumerate(lines):
        match = re.match(
            r"^    (?:@\w+\s+)?(?:public |private |internal )?(?:static )?func (\w+)", line)
        if match:
            found.append((index, match.group(1)))
    return found


def enclosing_body(lines: list[str], found: list[tuple[int, str]], index: int) -> str | None:
    """The body of the innermost function that contains `index`."""
    best: str | None = None
    for start, _name in found:
        if start > index:
            break
        depth = 0
        opened = False
        end = start
        for line_no in range(start, len(lines)):
            for character in lines[line_no]:
                if character == "{":
                    depth += 1
                    opened = True
                elif character == "}":
                    depth -= 1
            if opened and depth <= 0:
                end = line_no
                break
        if start <= index <= end:
            best = "\n".join(lines[start:end + 1])
    return best


class TheBridgeSurfaceIsClosedToo(unittest.TestCase):
    """The HTTP helpers are the daemon's own; none of them can turn into a socket call."""

    def bridge_surface(self) -> dict[str, set[str]]:
        surface: dict[str, set[str]] = {}
        for index, name in declarations():
            text = body(index)
            if re.search(r"perform(?:Read)?\(", text):
                continue
            pointers = set(re.findall(r"sessionPointer\.(\w+)", text))
            if pointers:
                surface.setdefault(name, set()).update(pointers)
        return surface

    def test_every_bridge_helper_is_in_the_inventory(self) -> None:
        surface = self.bridge_surface()
        self.assertEqual(sorted(set(surface) - set(BRIDGE_METHODS)), [],
                         "a bridge helper with no row in `BRIDGE_METHODS`")

    def test_the_inventory_names_no_helper_that_does_not_exist(self) -> None:
        surface = self.bridge_surface()
        self.assertEqual(sorted(set(BRIDGE_METHODS) - set(surface)), [],
                         "`BRIDGE_METHODS` names a method the actor does not have")

    def test_a_bridge_helper_serves_a_capability_or_says_why_not(self) -> None:
        cases = set(enum_cases())
        for method, capability in sorted(BRIDGE_METHODS.items()):
            if capability is None:
                continue
            assert capability is not None
            with self.subTest(method=method):
                self.assertIn(capability, cases,
                              f"`{method}` is filed under `{capability}`, which is not a capability")

    def test_no_bridge_helper_performs_an_rpc(self) -> None:
        for index, name in declarations():
            if name in SENDERS or name not in BRIDGE_METHODS:
                continue
            with self.subTest(method=name):
                self.assertNotRegex(body(index), r"perform(?:Read)?\(",
                                    f"`{name}` is filed as a bridge helper but dials the socket")

    def test_the_memory_helpers_are_the_routed_capability(self) -> None:
        # The one bridge row that *had* a second store: `/v1/bots/{bot}/memory` answered 422 for the
        # names the pane shows while the bot's text sat in its instruction documents.
        for method in ("memory", "memoryDocument", "saveMemoryDocument"):
            self.assertEqual(BRIDGE_METHODS.get(method), "botMemory")

    def test_the_client_never_builds_an_engine_frame(self) -> None:
        for path in (CLIENT, MODEL):
            with self.subTest(file=path.name):
                self.assertNotIn("EngineRPC(", strip_comments(path.read_text(encoding="utf-8")))


if __name__ == "__main__":
    unittest.main()
