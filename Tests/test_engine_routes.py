"""One routing table for every capability, and guards that keep it the only one.

Dunebot's apps can reach a host two ways — the daemon's HTTP routes and the agent engine's
JSON-RPC socket — and they used to choose between them ad hoc: `harnessOwns(bot)` in one place,
`enginePresence != .absent` in another, a raw `perform("session.list")` in a third. Every host
without an engine found the paths that had not been fixed yet, one report at a time.

`HostRoute` (`Sources/DuneKit/HostRoute.swift`) is now the table: each capability with its host
route, the engine RPC it used to be, and a support state. This file is the contract:

* the table and `docs/APP_ROUTING.md` agree in both directions;
* every `Support` state is exercised, and its presentation rule holds;
* the wire names live in one file and the adapter is the only caller, so a call site cannot
  invent an RPC;
* the daemon really serves the routes the table claims;
* nothing outside the transport can build an RPC frame — there is no second door to the engine;
* the shells draw what the table says, so a host with no engine never offers a control it cannot
  serve.

Swift does not build on this box, so these read the source. They fail on a *new* ad-hoc path, not
just on a regression of this refactor: the two "both directions" checks are the ones that matter —
a capability added to one side and not the other is a red test, not a silent divergence.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TABLE_FILE = ROOT / "Sources" / "DuneKit" / "HostRoute.swift"
ACTOR = ROOT / "Sources" / "DuneKit" / "GatewayClientActor.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
MAC_BAR = ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift"
PHONE_CHAT = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
PHONE_DRAWER = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationDrawer.swift"
MAC_PANEL = ROOT / "Apps" / "DuneMac" / "Workspace" / "MacBotPanel.swift"
STORE = ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceStore.swift"
GATE = ROOT / "Sources" / "DuneUI" / "HostCommandGate.swift"
DOC = ROOT / "docs" / "APP_ROUTING.md"
ROUTER = ROOT / "duned" / "src" / "main.rs"

TABLE = TABLE_FILE.read_text(encoding="utf-8")
ACTOR_SRC = ACTOR.read_text(encoding="utf-8")
MODEL_SRC = MODEL.read_text(encoding="utf-8")
DOC_SRC = DOC.read_text(encoding="utf-8")
ROUTER_SRC = ROUTER.read_text(encoding="utf-8")

#: Capabilities whose engine-side answer was never a JSON-RPC call, so the table records none.
#: `botMemory` is the newest: a bot's memory was the bridge's own HTTP route and is a named
#: instruction document on a Dunebot host — never an RPC, on either kind of host.
#: `routines` joined them when the host grew its own scheduler: an engine profile's schedules are
#: still `cron.manage`, but the client reaches them over HTTP through the bridge's per-bot proxy
#: route, so this table must not declare a frame nothing sends.
BRIDGE_ONLY = {"answer", "botDelete", "botMemory", "providers", "credentials", "routines"}


# --------------------------------------------------------------------------- helpers

def strip_comments(source: str) -> str:
    """Source without comments.

    Everything here counts *code*, and the table's own documentation quotes `perform("…")` while
    explaining why it is gone — a guard that read comments would fail on the sentence describing
    the thing it is checking for.
    """
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def body(source: str, anchor: str, end: str = "\n    }") -> str:
    """The text between two anchors, or "" when one is gone (a removed guard fails by name)."""
    if anchor not in source:
        return ""
    tail = source.split(anchor, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def block(source: str, start: str, stop: str) -> str:
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(stop, 1)[0] if stop in tail else tail


def pattern_names(text: str) -> list[str]:
    """The case names in a `case .a, .b(x):` pattern list."""
    names: list[str] = []
    for part in text.split(","):
        name = part.strip().lstrip(".").split("(")[0].strip()
        if name.isidentifier():
            names.append(name)
    return names


def enum_cases() -> list[str]:
    """The capability cases, in declaration order, out of `public enum HostRoute`."""
    declared = block(strip_comments(TABLE), "public enum HostRoute: String, CaseIterable", "}")
    cases: list[str] = []
    for line in declared.splitlines():
        line = line.strip()
        if not line.startswith("case "):
            continue
        for name in pattern_names(line[len("case "):]):
            cases.append(name)
    return cases


def arms(property_name: str) -> list[tuple[list[str], str]]:
    """`[(case names, returned expression)]` for one computed property's `switch self`.

    Multi-line pattern lists and shared arms (`case .a, .b: return nil`) are what make this worth
    doing properly: a reader that only looked at lines starting with `case` would miss half the
    table, which is exactly the drift these checks exist to catch.
    """
    source = body(strip_comments(TABLE), f"var {property_name}", end="\n    }")
    result: list[tuple[list[str], str]] = []
    current: list[str] = []
    for line in source.splitlines():
        stripped = line.strip()
        if stripped.startswith("case "):
            head = stripped[len("case "):]
            current = pattern_names(head.partition(":")[0])
            tail = head.partition(":")[2] if ":" in head else ""
            returned = re.search(r"return\s+(.+)$", tail)
            if returned:
                result.append((current, returned.group(1).strip()))
                current = []
            continue
        if current and stripped.startswith("."):
            head = stripped.partition(":")[0] if ":" in stripped else stripped
            current = current + pattern_names(head)
            continue
        returned = re.search(r"^return\s+(.+)$", stripped)
        if returned and current:
            result.append((current, returned.group(1).strip()))
            current = []
    return result


def value_for(property_name: str) -> dict[str, str]:
    """case → the expression that arm returns."""
    mapping: dict[str, str] = {}
    for cases, returned in arms(property_name):
        for case in cases:
            mapping[case] = returned
    return mapping


def support_states() -> dict[str, str]:
    """case → support state (`host` / `engineOnly` / `unsupportedOnEngineFreeHost`)."""
    states: dict[str, str] = {}
    for case, returned in value_for("support:").items():
        found = re.match(r"\.(\w+)", returned)
        if found:
            states[case] = found.group(1)
    return states


def host_routes() -> dict[str, str]:
    """case → `"METHOD /path"`, for the capabilities that have one."""
    routes: dict[str, str] = {}
    for case, returned in value_for("hostRoute").items():
        literal = re.match(r'"([A-Z|]+) (\S+)"', returned)
        if literal:
            routes[case] = f"{literal.group(1)} {literal.group(2)}"
    return routes


def declared_rpcs() -> dict[str, str]:
    """token → wire name, from `static let <token> = EngineRPC("<name>")`."""
    return dict(re.findall(r"static let (\w+) = EngineRPC\(\"([a-z_.]+)\"\)",
                           strip_comments(TABLE)))


def rpcs_used_by_adapter() -> set[str]:
    """Every `EngineRPC` token the adapter actually sends."""
    code = strip_comments(ACTOR_SRC)
    used = set(re.findall(r"perform(?:Read)?\(\s*\.(\w+)", code))
    used |= set(re.findall(r"EngineRPC\.(\w+)", code))
    used |= set(re.findall(r"rpc\s*==\s*\.(\w+)", code))
    return used


def docs_rows() -> dict[str, dict[str, str]]:
    """Capability → {host, rpc, support} from the markdown table."""
    rows: dict[str, dict[str, str]] = {}
    for line in DOC_SRC.splitlines():
        if not line.startswith("| `"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if len(cells) < 4:
            continue
        rows[cells[0].strip("`")] = {"host": cells[1], "rpc": cells[2],
                                     "support": cells[3].strip("`")}
    return rows


# --------------------------------------------------------------------------- the table is data

class TheTableIsData(unittest.TestCase):
    def test_it_holds_the_whole_inventory(self) -> None:
        cases = enum_cases()
        self.assertGreaterEqual(len(cases), 20, "the inventory named twenty-two capabilities")
        self.assertEqual(len(cases), len(set(cases)), "one case per capability")

    def test_every_capability_answers_its_three_questions(self) -> None:
        cases = enum_cases()
        for prop in ("hostRoute", "engineRPC", "support", "isUserControl"):
            answered = set(value_for(prop))
            missing = [case for case in cases if case not in answered]
            self.assertEqual(missing, [], f"`{prop}` does not answer for {missing}")

    def test_a_sentence_exists_for_every_refusal(self) -> None:
        # `reason` has a `default:` arm for the capabilities that are always available; what
        # matters is that the refusal states have their own words.
        reason = block(strip_comments(TABLE), "var reason: String {", "\n    }")
        self.assertIn("default:", reason)
        self.assertIn("live in the agent engine", TABLE)
        self.assertIn("Steering needs a turn that is running", TABLE)

    def test_each_support_state_is_used_and_says_what_it_means(self) -> None:
        states = support_states()
        for state in ("host", "engineOnly"):
            self.assertIn(state, states.values(),
                          f"`{state}` is a state the app can take; the table must exercise it")
        self.assertEqual(states.get("botCreate"), "host")
        # The conversation's verbs are the host's now: the daemon serves them from its own store.
        for case in ("sessionCreate", "sessionArchive", "sessionTitle", "sessionCompress",
                     "sessionHidden", "sessionSteer", "skillsManage"):
            self.assertEqual(states.get(case), "host", f"`{case}` should be served by the host")
        # The wrong-shape state is still declared, and nothing is in it: a capability that drifted
        # back into it would be hidden on an engine-free host over a route that exists.
        declared = block(strip_comments(TABLE), "enum Support:", "}")
        self.assertIn("case unsupportedOnEngineFreeHost", declared,
                      "the state is declared for the next capability with no equivalent")
        self.assertEqual({case for case, state in states.items()
                          if state == "unsupportedOnEngineFreeHost"},
                         set(),
                         "no capability is the wrong shape any more — the host serves them")

    def test_the_engine_only_set_is_the_one_the_report_found(self) -> None:
        states = support_states()
        # Only the two that are frames on a socket: closing a session, and the handshake.
        self.assertEqual({case for case, state in states.items() if state == "engineOnly"},
                         {"sessionClose", "capabilities"},
                         "everything else is the daemon's own route")

    def test_every_host_capability_but_the_bridge_only_ones_records_its_rpc(self) -> None:
        routes = host_routes()
        states = support_states()
        self.assertEqual(set(routes), {case for case, state in states.items() if state == "host"},
                         "exactly the `host` capabilities answer with a route")
        recorded = {case for case, returned in value_for("engineRPC").items() if returned != "nil"}
        self.assertEqual(recorded, set(states) - BRIDGE_ONLY,
                         "the engine RPC a host route replaces is recorded wherever one exists")
        self.assertEqual(value_for("engineRPC").get("botEdit"), ".profilesConfigure")
        self.assertEqual(value_for("engineRPC").get("sessionsList"), ".sessionList")

    def test_a_capability_can_speak_more_than_one_wire_name(self) -> None:
        declared = declared_rpcs()
        for token, wire in (("sessionResume", "session.resume"),
                            ("sessionHistory", "session.history"),
                            ("fileAttach", "file.attach"),
                            ("imageAttachBytes", "image.attach_bytes")):
            self.assertEqual(declared.get(token), wire)
        source = block(strip_comments(TABLE), "var engineRPCs: [EngineRPC] {", "\n    }")
        self.assertIn("case .transcript: return [.sessionResume, .sessionHistory, .sessionEventsSince]",
                      source)
        self.assertIn("case .attach: return [.fileAttach, .imageAttachBytes]", source)


# --------------------------------------------------------------------------- both directions

class TheTableAndTheCallSitesAgree(unittest.TestCase):
    def test_every_wire_name_lives_in_the_table_and_only_there(self) -> None:
        for path in list((ROOT / "Sources").rglob("*.swift")) + list((ROOT / "Apps").rglob("*.swift")):
            if path.name == "HostRoute.swift":
                continue
            self.assertNotIn("EngineRPC(", strip_comments(path.read_text(encoding="utf-8")),
                             f"{path.name} builds a wire name; only HostRoute.swift may")
        self.assertGreaterEqual(len(declared_rpcs()), 20, "the actor sends more than twenty methods")

    def test_no_call_site_spells_an_rpc(self) -> None:
        for path in list((ROOT / "Sources").rglob("*.swift")) + list((ROOT / "Apps").rglob("*.swift")):
            code = strip_comments(path.read_text(encoding="utf-8"))
            self.assertEqual(re.findall(r'perform(?:Read)?\(\s*"', code), [],
                             f"{path.name} calls an RPC by name; the table's token is the only way")

    def test_the_adapter_is_the_only_caller(self) -> None:
        declared = set(declared_rpcs())
        callers = []
        for path in list((ROOT / "Sources").rglob("*.swift")) + list((ROOT / "Apps").rglob("*.swift")):
            code = strip_comments(path.read_text(encoding="utf-8"))
            # A table token, not any `perform(.x)`: SwiftUI's haptic performer is `.perform(.alignment)`
            # and is none of this.
            if any(token in declared for token in re.findall(r"perform(?:\(\s*|Read\(\s*)\.(\w+)",
                                                            code)):
                callers.append(path.name)
        self.assertEqual(callers, ["GatewayClientActor.swift"],
                         "`perform` is the transport adapter's; everything else asks a route")

    def test_a_declared_rpc_is_sent_and_a_sent_rpc_is_declared(self) -> None:
        declared = declared_rpcs()
        used = rpcs_used_by_adapter()
        self.assertEqual(sorted(set(declared) - used), [],
                         "a declared wire name nothing sends — the table would be lying")
        self.assertEqual(sorted(used - set(declared)), [],
                         "the adapter sends a name the table does not declare")

    def test_every_capability_rpc_is_one_of_them(self) -> None:
        declared = declared_rpcs()
        source = block(strip_comments(TABLE), "var engineRPCs: [EngineRPC] {", "\n    }")
        tokens = [token for group in re.findall(r"\[([^\]]*)\]", source)
                  for token in re.findall(r"\.(\w+)", group)]
        self.assertGreaterEqual(len(tokens), 4, "transcript and attach each speak two")
        for token in tokens:
            self.assertIn(token, declared, f"engineRPCs names `{token}`, which is not declared")

    def test_every_capability_is_decided_by_the_one_function(self) -> None:
        decision = block(strip_comments(TABLE), "func path(on engine: HostKind", "\n    }")
        for fragment in ("case .host:", "case .engineOnly, .unsupportedOnEngineFreeHost:",
                         ".unavailable(reason)"):
            self.assertIn(fragment, decision)
        self.assertIn("if engineServed, let rpc = engineRPC { return .engine(rpc) }", decision)


class TheTableMatchesTheDocumentation(unittest.TestCase):
    def test_every_case_has_a_docs_row_and_every_row_a_case(self) -> None:
        rows = docs_rows()
        self.assertEqual([case for case in enum_cases() if case not in rows], [],
                         "a capability the doc does not list")
        self.assertEqual([name for name in rows if name not in set(enum_cases())], [],
                         "a documented capability the table does not have")

    def test_the_docs_table_names_every_conversation_verb_and_its_route(self) -> None:
        rows = docs_rows()
        table = host_routes()
        for case in ("sessionCreate", "sessionArchive", "sessionTitle", "sessionCompress",
                     "sessionHidden", "sessionSteer", "skillsManage"):
            with self.subTest(case=case):
                self.assertIn(case, rows, "the docs table does not list the capability")
                self.assertEqual(rows[case]["support"], "host")
                # The doc names the route the daemon serves, spelled the way the daemon spells it.
                self.assertIn(table[case].split(" ", 1)[1], DOC_SRC,
                              f"the doc does not name {table[case]}")

    def test_the_docs_state_the_same_support_as_the_table(self) -> None:
        rows = docs_rows()
        for case, state in support_states().items():
            self.assertEqual(rows.get(case, {}).get("support"), state,
                             f"docs and table disagree about `{case}`")

    def test_the_docs_name_the_rpcs_the_table_declares(self) -> None:
        declared = set(declared_rpcs().values())
        for case, row in docs_rows().items():
            if row["rpc"].startswith("—"):
                continue
            for name in re.findall(r"`([a-z_]+\.[a-z_.]+)`", row["rpc"]):
                self.assertIn(name, declared,
                              f"`{case}` documents `{name}`, which is not a declared wire name")

    def test_the_docs_name_the_routes_the_table_claims(self) -> None:
        for route in set(host_routes().values()):
            self.assertIn(f"`{route}`", DOC_SRC, f"the doc does not list {route}")

    def test_how_to_add_a_capability_is_written_down(self) -> None:
        self.assertIn("## Adding a capability", DOC_SRC)
        self.assertIn("docs/APP_ROUTING.md",
                      (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8"))


class TheDaemonServesTheRoutesTheTableClaims(unittest.TestCase):
    """A host route is only a route if `duned`'s router has it."""

    def test_each_host_route_is_a_route_the_daemon_serves(self) -> None:
        routes = host_routes()
        self.assertGreaterEqual(len(routes), 10, "the table names the daemon's routes")
        statements = strip_comments(ROUTER_SRC).split(".route(")[1:]
        for case, route in routes.items():
            methods, path = route.split(" ", 1)
            verb = methods.split("|")[0].lower()
            # The daemon spells a bot `{profile}` and a turn `{turn_id}`; the table names the
            # capability's own argument, so normalise the placeholder the way a reader would.
            concrete = path.replace("{bot}", "{profile}").replace("{turn}", "{turn_id}")
            matched = [statement for statement in statements
                       if f'"{concrete}"' in statement
                       and f"{verb}(" in statement.split(f'"{concrete}"', 1)[1][:400]]
            self.assertTrue(matched, f"`{case}` claims {route}; the router does not serve it")


class APresentationFollowsTheTable(unittest.TestCase):
    def test_a_host_capability_is_always_offered(self) -> None:
        source = block(strip_comments(TABLE), "func presentation(on engine: HostKind", "\n    }")
        self.assertIn("case .host:", source)
        self.assertIn("return .available", source)

    def test_an_engine_only_control_is_disabled_and_plumbing_is_hidden(self) -> None:
        source = block(strip_comments(TABLE), "func presentation(on engine: HostKind", "\n    }")
        self.assertIn("return isUserControl ? .disabled(reason: reason) : .hidden", source)

    def test_an_unsupported_capability_is_not_offered_at_all(self) -> None:
        source = block(strip_comments(TABLE), "func presentation(on engine: HostKind", "\n    }")
        arm = block(source, "case .unsupportedOnEngineFreeHost:", "case .")
        self.assertIn("return .hidden", arm)

    def test_a_refusal_is_a_sentence_not_a_socket_error(self) -> None:
        self.assertIn("public struct HostRouteRefusal", TABLE)
        self.assertIn("route.reason", TABLE)
        self.assertIn(
            "if case .unavailable = path(for: route, bot: bot) { throw HostRouteRefusal(route) }",
            MODEL_SRC)


class TheShellsAskTheTable(unittest.TestCase):
    def test_both_composers_gate_their_native_verbs(self) -> None:
        for path in (MAC_BAR, PHONE_CHAT):
            code = path.read_text(encoding="utf-8")
            self.assertIn("HostCommandGate.allowed(", code,
                          f"{path.name} hardcodes its native verbs")
            self.assertIn("presentation: model.presentation", code)
            self.assertNotIn("nativeActions: [.help", code,
                             "a literal native set is the ad-hoc list this replaced")

    def test_the_gate_reads_routes_not_names(self) -> None:
        code = strip_comments(GATE.read_text(encoding="utf-8"))
        self.assertIn("var hostRoutes: [HostRoute]", code)
        self.assertIn("case .newSession:", code)
        self.assertIn("case .resetConversation:", code)
        self.assertIn("case .compact:", code)
        self.assertIn("allSatisfy", code)

    def test_the_session_lifecycle_controls_are_gated(self) -> None:
        self.assertIn("model.isAvailable(.sessionCompress)",
                      MAC_PANEL.read_text(encoding="utf-8"))
        self.assertIn("model.isAvailable(.sessionCompress)",
                      STORE.read_text(encoding="utf-8"))
        self.assertIn("model.isAvailable(.sessionCreate)",
                      STORE.read_text(encoding="utf-8"))
        self.assertIn("canReset", PHONE_DRAWER.read_text(encoding="utf-8"))
        self.assertIn("model.isAvailable(.sessionCreate)",
                      PHONE_CHAT.read_text(encoding="utf-8"))

    def test_the_model_refuses_before_it_dials(self) -> None:
        for anchor in ("public func newSession(model: String? = nil, provider: String? = nil) async {",
                       "public func compressNow() async {"):
            entry = body(MODEL_SRC, anchor)
            self.assertIn("if case .unavailable(let why) = path(for:", entry,
                          f"{anchor.partition('(')[0]} must ask the table before it dials")
        # Reset asks the same question with a switch, because it now has three answers: unavailable,
        # the host's route, or the engine's three verbs.
        reset = body(MODEL_SRC, "public func resetConversation() async {")
        self.assertIn("switch path(for: .sessionCreate, bot: bot)", reset)
        self.assertIn("case .unavailable(let why):", reset)
        self.assertIn("case .host:", reset)
        self.assertIn("case .engine:", reset)

    def test_the_host_route_writes_are_wired(self) -> None:
        # The two capabilities that had no HTTP write path at all before this.
        self.assertIn("switch hostPath(for: .botCreate)", MODEL_SRC)
        self.assertIn("try await client.createBot(", MODEL_SRC)
        self.assertIn("if case .host = path(for: .botEdit, bot: botID)", MODEL_SRC)
        self.assertIn("try await client.editBot(botID, persona: nil, model: model, driver: nil)",
                      MODEL_SRC)
        self.assertIn("try await client.editBot(botID, persona: text, model: nil, driver: nil)",
                      MODEL_SRC)


class NothingCanBypassTheTable(unittest.TestCase):
    """The startup guard.

    A host whose roster said `harness: true` and whose engine route was refused must see no engine
    call at all — so there must be no second door to the socket: no frame built outside the
    transport, no socket dialled outside the transports, and the model asking the table before it
    dials rather than testing a socket state per capability.
    """

    def test_only_the_transport_builds_a_frame(self) -> None:
        allowed = {"GatewayClientActor.swift", "JSONRPC.swift"}
        offenders = [path.name
                     for path in list((ROOT / "Sources").rglob("*.swift"))
                     + list((ROOT / "Apps").rglob("*.swift"))
                     if "RPCRequest(" in strip_comments(path.read_text(encoding="utf-8"))
                     and path.name not in allowed]
        self.assertEqual(offenders, [],
                         "a JSON-RPC frame outside the transport is a call that skips the table")

    def test_only_the_transports_dial(self) -> None:
        allowed = {"GatewayClientActor.swift", "GatewayTransport.swift", "BotEventsClient.swift",
                   "LocalComputerService.swift", "ComputerBrowser.swift", "VoiceTransport.swift"}
        offenders = [path.name
                     for path in list((ROOT / "Sources").rglob("*.swift"))
                     + list((ROOT / "Apps").rglob("*.swift"))
                     if re.search(r"GatewayTransport\.webSocket\(|URLSessionWebSocketTask\(",
                                  strip_comments(path.read_text(encoding="utf-8")))
                     and path.name not in allowed]
        self.assertEqual(offenders, [], "only the transports may dial")

    def test_the_engine_free_host_is_never_dialled_again(self) -> None:
        self.assertIn("case absent", MODEL_SRC)
        self.assertIn("await client.disconnect()", MODEL_SRC)
        self.assertIn("if enginePresence != .absent {\n            do {\n                try await client.connect()",
                      MODEL_SRC, "the socket is not dialled on a host that said it has no engine")
        self.assertGreaterEqual(MODEL_SRC.count("path(for:"), 5,
                                "the shells' entry points ask the table, not a socket state")


if __name__ == "__main__":
    unittest.main()
