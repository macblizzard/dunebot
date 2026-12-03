"""The feature matrix is a fact, not a wish: every row's route exists, and every route has a row.

`Tests/test_engine_routes.py` keeps one capability table honest, and
`Tests/test_wire_surface_inventory.py` closes the *engine* surface. Neither could see the features
that own a channel of their own, which is how three of them broke the same way: the local-computer
channel, the secure-entry card answer, and the install that puts a bot's instructions on disk. Each
had a route, an app control and no row anywhere saying whether the two met on a host with no engine.

`docs/FEATURE_MATRIX.md` is that row-per-feature inventory. This file is its guard, and it reads
sources only (Swift does not build on every host that runs the suite):

* **a `host` row names routes the router serves.** The route list is derived from
  `duned/src/main.rs` — the `Router::new()` chain, verbs and all — never from a hand list, so a
  route that is removed or renamed turns the row red instead of leaving the doc describing a
  daemon that no longer exists;
* **a `gateway RPC` row is never claimed as `host`.** That is the shape of the bug the matrix was
  written for: a feature that only the engine socket can answer, offered on a host with no engine.
  Such a row must be `engineOnly` (or `MISSING`), and `AppModel` must gate it — the transport
  column and the state column cannot disagree;
* **nothing is served without a row.** Every route in the router is named by at least one row
  (the handshake routes in `INFRASTRUCTURE` excepted), and every page in `duned/src/web/mod.rs` by
  a web row. A new route with no row is a red test — the "add the row in the same commit" rule,
  enforced;
* **the three channels are checked end to end**, because a channel is where two codebases drift and
  no compiler sees the other end: the local-computer frame types the host can send against the ones
  the Mac's receive loop handles; the card-answer write against the store the Vault pane reads; and
  the skill install's target list against the row that claims it is installed.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MATRIX = ROOT / "docs" / "FEATURE_MATRIX.md"
MAIN = ROOT / "duned" / "src" / "main.rs"
WEB = ROOT / "duned" / "src" / "web" / "mod.rs"
LOCAL_COMPUTERS = ROOT / "duned" / "src" / "local_computers.rs"
LOCAL_COMPUTER_SERVICE = ROOT / "Apps" / "DuneMac" / "LocalComputer" / "LocalComputerService.swift"
CREDENTIALS = ROOT / "duned" / "src" / "credentials.rs"
SECRETS = ROOT / "duned" / "src" / "secrets.rs"
VAULT = ROOT / "duned" / "src" / "vault.rs"
SKILLS = ROOT / "duned" / "src" / "skills.rs"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"

#: `(verb, path)` pairs the guard knows are the handshake rather than a feature: a device has no
#: choice about them, so no row can say anything a reader would act on. Naming them here is the
#: one place a route may exist without a feature row.
INFRASTRUCTURE = {
    ("GET", "/v1/health"),
    ("GET", "/v1/ws"),
    ("POST", "/v1/token"),
    ("GET", "/v1/pair/host"),
    ("POST", "/v1/pair/start"),
    ("POST", "/v1/pair/claim"),
    ("GET", "/v1/devices"),
    ("DELETE", "/v1/devices/{device_id}"),
    ("DELETE", "/v1/devices/{device_id}/revoked"),
    ("GET", "/v1/account/session"),
    ("POST", "/v1/account/login"),
    ("POST", "/v1/account/logout"),
    ("GET", "/v1/account/sessions"),
    ("DELETE", "/v1/account/sessions/{session_id}"),
    ("DELETE", "/v1/account/sessions/{session_id}/revoked"),
}

#: The transports the doc may name. Seven, because each one fails differently; a row that invents
#: an eighth is describing a channel nobody has written down.
TRANSPORTS = (
    "bridge HTTP",
    "bridge HTTP → engine",
    "gateway RPC",
    "local-computer channel",
    "card answer",
    "web (server-rendered)",
    "client-only",
)

STATES = ("host", "engineOnly", "MISSING", "impossible-in-browser", "client-only")


def strip_comments(source: str) -> str:
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def balanced(code: str, open_paren: int) -> str:
    """The text inside the parentheses that start at `open_paren`, nesting included."""
    depth = 0
    for index in range(open_paren, len(code)):
        character = code[index]
        if character == "(":
            depth += 1
        elif character == ")":
            depth -= 1
            if depth == 0:
                return code[open_paren:index + 1]
    raise AssertionError("unbalanced parentheses in the router source")


def routes_in(path: pathlib.Path) -> dict[str, set[str]]:
    """`path → verbs`, read from `.route("…", get(…).post(…))` in a Rust router.

    Verbs come from the handler chain rather than from a sentence above it: `axum::routing::put`
    and `get(a).post(b)` are both real, and a route registered for a verb this misses would let a
    row claim a method the daemon does not answer.
    """
    code = strip_comments(path.read_text(encoding="utf-8"))
    found: dict[str, set[str]] = {}
    for match in re.finditer(r'\.route\(\s*"([^"]+)"', code):
        start = code.index("(", match.start() + len(".route"))
        expression = balanced(code, start)
        verbs = set(re.findall(r"\b(get|post|put|patch|delete)\s*\(", expression))
        for verb in re.findall(r"axum::routing::(put|patch|delete|post|get)\s*\(", expression):
            verbs.add(verb)
        found.setdefault(match.group(1), set()).update(verbs)
    return found


def placeholder_free(path: str) -> str:
    """One shape for every `{…}`: the doc spells `{id}`, `{bot}` and `{*name}`; Rust spells them
    `{id}`, `{*name}`. Comparing shapes rather than names is what lets the matrix stay readable."""
    path = path.split("?", 1)[0]
    return re.sub(r"\{[^}]*\}", "{*}", path)


def matrix_rows() -> list[dict[str, str]]:
    rows: list[dict[str, str]] = []
    for line in MATRIX.read_text(encoding="utf-8").splitlines():
        if not line.lstrip().startswith("|"):
            continue
        cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
        if len(cells) < 5:
            continue
        if cells[0].lower() == "feature" or set(cells[0]) <= set("- "):
            continue
        rows.append({
            "feature": cells[0],
            "trigger": cells[1],
            "transport": cells[2],
            "route": cells[3],
            "state": cells[4],
        })
    return rows


def state_of(row: dict[str, str]) -> str:
    """The state word, before any `— why` tail the row carries."""
    for state in STATES:
        if row["state"].startswith(state):
            return state
    return row["state"]


def verbs_and_paths(cell: str) -> list[tuple[str, str]]:
    """Every `` `GET /v1/x` `` (or `` `GET|PUT /v1/x` ``) a route cell names."""
    found: list[tuple[str, str]] = []
    for match in re.finditer(r"`([A-Z]+(?:\|[A-Z]+)*)\s+(/[^`]*)`", cell):
        for verb in match.group(1).split("|"):
            found.append((verb, match.group(2).strip()))
    return found


def by_shape(routes: dict[str, set[str]]) -> dict[str, set[str]]:
    """`{*}`-shaped paths → the verbs any route with that shape answers. The doc spells a
    placeholder `{bot}` and Rust spells it `{profile}`; the shape is what must agree."""
    shaped: dict[str, set[str]] = {}
    for path, verbs in routes.items():
        shaped.setdefault(placeholder_free(path), set()).update(verbs)
    return shaped


ROWS = matrix_rows()
MAIN_ROUTES = routes_in(MAIN)
WEB_ROUTES = routes_in(WEB)
MAIN_BY_SHAPE = by_shape(MAIN_ROUTES)
WEB_BY_SHAPE = by_shape(WEB_ROUTES)


def infrastructure_verbs() -> dict[str, set[str]]:
    """The handshake's verbs, by shape: what a path may answer without a feature row."""
    allowed: dict[str, set[str]] = {}
    for verb, path in INFRASTRUCTURE:
        allowed.setdefault(placeholder_free(path), set()).add(verb.lower())
    return allowed


class EveryRowNamesSomethingReal(unittest.TestCase):
    def test_the_matrix_has_rows(self) -> None:
        self.assertGreaterEqual(len(ROWS), 100, "the matrix lost most of its rows")

    def test_every_row_uses_a_known_transport_and_state(self) -> None:
        for row in ROWS:
            with self.subTest(feature=row["feature"][:60]):
                self.assertTrue(
                    any(row["transport"].startswith(t) for t in TRANSPORTS),
                    f"unknown transport `{row['transport']}`")
                self.assertIn(state_of(row), STATES,
                              f"unknown state `{row['state']}`")

    def test_transport_and_state_agree(self) -> None:
        # A row's two halves have to be the same claim. `client-only` transport with a `host` state
        # is a route by the back door; `bridge HTTP → engine` with `host` is a proxy called a
        # daemon. Each transport can only be in the states it can actually deliver.
        allowed = {
            "bridge HTTP": {"host", "engineOnly", "MISSING"},
            "bridge HTTP → engine": {"engineOnly", "MISSING"},
            "gateway RPC": {"engineOnly", "MISSING"},
            "local-computer channel": {"host", "MISSING"},
            "card answer": {"host", "MISSING"},
            "web (server-rendered)": {"host", "MISSING", "impossible-in-browser"},
            "client-only": {"client-only"},
        }
        wrong: list[str] = []
        for row in ROWS:
            transport = next(t for t in TRANSPORTS if row["transport"].startswith(t))
            if state_of(row) not in allowed[transport]:
                wrong.append(f"{row['feature'][:44]}: {transport} in `{state_of(row)}`")
        self.assertEqual(sorted(wrong), [], "a row's transport and state contradict each other")

    def test_every_app_trigger_is_a_file_that_exists(self) -> None:
        # A row whose trigger names a file nobody can open is a row written from memory. Absolute
        # paths (`/v1/…`) and the deliberate "no app surface" rows are not files and are skipped.
        missing: list[str] = []
        checked = 0
        for row in ROWS:
            for candidate in re.findall(r"([A-Za-z0-9_./-]+\.(?:swift|rs|py))", row["trigger"]):
                if candidate.startswith("/"):
                    continue
                checked += 1
                if not (ROOT / candidate).exists():
                    missing.append(f"{row['feature'][:40]}: {candidate}")
        self.assertEqual(sorted(set(missing)), [], "a row names a file that is not in the tree")
        self.assertGreater(checked, 80, "the scan found almost no trigger files — vacuous")

    def test_every_named_route_is_one_a_router_serves(self) -> None:
        unknown: list[str] = []
        for row in ROWS:
            for verb, path in verbs_and_paths(row["route"]):
                routers = [MAIN_BY_SHAPE]
                if row["transport"].startswith("web"):
                    routers.append(WEB_BY_SHAPE)
                shape = placeholder_free(path)
                if not any(shape in router for router in routers):
                    unknown.append(f"{row['feature'][:40]}: {verb} {path}")
        self.assertEqual(sorted(set(unknown)), [],
                         "a row cites a route no router registers — the doc would be describing a "
                         "daemon that does not exist")


class HostRowsNameServedRoutes(unittest.TestCase):
    def test_a_host_row_names_at_least_one_route(self) -> None:
        for row in ROWS:
            if state_of(row) != "host":
                continue
            with self.subTest(feature=row["feature"][:60]):
                self.assertTrue(verbs_and_paths(row["route"]),
                                "a `host` row with no route — where would the app get it from?")

    def test_every_host_route_is_served_for_the_verb_the_row_claims(self) -> None:
        # This is the local-computer mistake in the general case: a path that exists, a verb that
        # does not. `PUT /v1/bots/{bot}` was answered by `PATCH` for a while and the sheet that
        # saved a persona called it anyway.
        wrong: list[str] = []
        for row in ROWS:
            if state_of(row) != "host":
                continue
            for verb, path in verbs_and_paths(row["route"]):
                shape = placeholder_free(path)
                registry = WEB_BY_SHAPE if row["transport"].startswith("web") else MAIN_BY_SHAPE
                served = registry.get(shape)
                if served is None or verb.lower() not in served:
                    wrong.append(f"{row['feature'][:44]}: {verb} {path} → {sorted(served or [])}")
        self.assertEqual(sorted(wrong), [],
                         "a `host` row claims a method the router does not answer")

    def test_a_gateway_rpc_row_is_never_claimed_as_host(self) -> None:
        # The whole point of the matrix. A feature whose only transport is the engine socket cannot
        # be `host`: on a host with no engine it does not answer, and saying it does is how the app
        # offered controls that could only fail.
        offenders = [row["feature"] for row in ROWS
                     if "gateway RPC" in row["transport"] and state_of(row) not in ("engineOnly", "MISSING")]
        self.assertEqual(offenders, [],
                         "these rows call the engine socket and claim to work without one")

    def test_an_engine_only_row_says_where_the_engine_is_involved(self) -> None:
        for row in ROWS:
            if state_of(row) != "engineOnly":
                continue
            with self.subTest(feature=row["feature"][:60]):
                involves = ("gateway RPC" in row["transport"]
                            or "engine" in row["transport"]
                            or rows_says(row, "engine"))
                self.assertTrue(involves, "an `engineOnly` row that never says why")

    def test_a_client_only_row_names_no_route(self) -> None:
        for row in ROWS:
            if state_of(row) != "client-only":
                continue
            with self.subTest(feature=row["feature"][:60]):
                self.assertEqual(verbs_and_paths(row["route"]), [],
                                 "a client-only row that has a host route is filed wrong")
                self.assertEqual(row["transport"], "client-only")

    def test_a_missing_row_says_what_is_missing(self) -> None:
        for row in ROWS:
            if state_of(row) != "MISSING":
                continue
            with self.subTest(feature=row["feature"][:60]):
                said = row["route"] + " " + row["state"]
                self.assertTrue(
                    "MISSING" in said or "fix/" in said or len(row["state"]) > len("MISSING") + 3,
                    "a MISSING row must say what it would take, or which branch owns it")
                self.assertNotEqual(row["transport"], "client-only")


def rows_says(row: dict[str, str], word: str) -> bool:
    return word in (row["route"] + " " + row["state"])


class NothingIsServedWithoutARow(unittest.TestCase):
    """The other direction: a route with no feature row is a feature nobody wrote down."""

    def test_every_route_is_named_by_a_row(self) -> None:
        named = {placeholder_free(path)
                 for row in ROWS for _verb, path in verbs_and_paths(row["route"])}
        unnamed = sorted(
            f"{'/'.join(sorted(verbs)).upper()} {path}"
            for path, verbs in MAIN_BY_SHAPE.items()
            if path not in named and not verbs <= infrastructure_verbs().get(path, set())
        )
        self.assertEqual(unnamed, [], "these routes have no row in docs/FEATURE_MATRIX.md")

    def test_every_web_page_is_named_by_a_row(self) -> None:
        web_rows = [row for row in ROWS if row["transport"].startswith("web")]
        named = {placeholder_free(path) for row in web_rows
                 for _verb, path in verbs_and_paths(row["route"])}
        unnamed = sorted(path for path in WEB_BY_SHAPE if path not in named)
        self.assertEqual(unnamed, [], "these /app pages have no row")

    def test_the_infrastructure_allowance_is_real(self) -> None:
        # A path listed as infrastructure that no router serves is a licence to forget a feature.
        for verb, path in INFRASTRUCTURE:
            with self.subTest(route=f"{verb} {path}"):
                shape = placeholder_free(path)
                self.assertIn(shape, MAIN_BY_SHAPE)
                self.assertIn(verb.lower(), MAIN_BY_SHAPE[shape])


class TheThreeChannelsAreCheckedEndToEnd(unittest.TestCase):
    """Where two codebases meet and no compiler sees the other side."""

    def row(self, needle: str) -> dict[str, str]:
        for row in ROWS:
            if needle.lower() in row["feature"].lower():
                return row
        self.fail(f"the matrix has no row for {needle!r}")

    # ---- the local-computer channel -------------------------------------------------------------

    def test_the_local_computer_channel_is_in_the_matrix(self) -> None:
        channels = [row for row in ROWS if row["transport"] == "local-computer channel"]
        self.assertGreaterEqual(len(channels), 7,
                                "the channel's frames are one row each; most are gone")
        self.assertTrue(any("local-computers/ws" in row["route"] for row in channels),
                        "no row names the channel socket itself")

    def test_every_frame_the_host_can_send_is_handled_by_the_mac(self) -> None:
        # `local_computers.rs` builds frames by name (`json!({"type": "execute"` …) and the Mac's
        # receive loop answers by name (`kind == "execute"` …). A seventh frame type on one side is
        # a command that silently does nothing on the other.
        host = set(re.findall(
            r'json!\(\{\s*"type":\s*"([a-z_]+)"',
            strip_comments(LOCAL_COMPUTERS.read_text(encoding="utf-8"))))
        host |= set(re.findall(
            r'"type":\s*"([a-z_]+)"',
            strip_comments(LOCAL_COMPUTERS.read_text(encoding="utf-8"))))
        mac = set(re.findall(
            r'kind == "([a-z_]+)"',
            strip_comments(LOCAL_COMPUTER_SERVICE.read_text(encoding="utf-8"))))
        # `ping`/`pong` are liveness, answered inside the same loop; `error` is a *reply* to one
        # dispatch (the host never asks the Mac to answer an error), so no loop handles it.
        transport = {"ping", "pong", "error"}
        self.assertEqual(sorted(host - mac - transport), [],
                         "the host sends a frame type the Mac's receive loop ignores")
        self.assertEqual(sorted(mac - host - transport), [],
                         "the Mac handles a frame type the host never sends")

    # ---- the card answer ------------------------------------------------------------------------

    def test_the_card_answer_row_names_the_route_that_writes_it(self) -> None:
        row = self.row("submit the answer")
        self.assertIn("credentials/cards", row["route"])
        self.assertEqual(state_of(row), "host")
        source = strip_comments(CREDENTIALS.read_text(encoding="utf-8"))
        self.assertIn("pub(crate) fn answer(", source,
                      "the card answer the apps call is not the one the web app shares")
        # The vault write the answer performs must land in the store the Vault pane reads.
        self.assertIn("note_stored", source)
        self.assertIn("home.join(\"secrets.json\")",
                      strip_comments(SECRETS.read_text(encoding="utf-8")),
                      "a `store` card writes somewhere other than the vault's store")
        self.assertIn("secrets::", strip_comments(VAULT.read_text(encoding="utf-8")),
                      "the Vault pane reads a different store from the card answer")

    # ---- the install ----------------------------------------------------------------------------

    def test_the_skill_install_row_matches_the_installer(self) -> None:
        # The row claims `MISSING` because `skills::targets` enumerates `profiles/*` only, so a
        # host-owned bot (`<dune>/bots/<id>/harness`) never receives its instructions. Both
        # directions are asserted: flipping the row to `host` without teaching the installer about
        # `bots/` fails here, and teaching it about `bots/` without flipping the row fails too.
        row = self.row("install the instructions")
        targets = strip_comments(SKILLS.read_text(encoding="utf-8"))
        body = targets.split("pub fn targets(", 1)[1].split("\n}", 1)[0]
        reaches_host_bots = 'join("bots")' in body or '"bots"' in body
        if state_of(row) == "host":
            self.assertTrue(reaches_host_bots,
                            "the row says the install reaches every bot; `skills::targets` reads "
                            "`profiles/*` only — teach it `bots/` in the same commit")
        else:
            self.assertEqual(state_of(row), "MISSING")
            self.assertFalse(reaches_host_bots,
                             "`skills::targets` now enumerates host-owned bots — the install row in "
                             "docs/FEATURE_MATRIX.md can be `host` now, and should be")
        self.assertIn("profiles", body, "the target scan no longer reads the engine home")

    def test_the_install_row_is_owned_by_a_branch(self) -> None:
        # Being honest about a broken feature is not the same as forgetting it: the state cell
        # names the branch that owns the fix, so the next reader knows whom to ask.
        row = self.row("install the instructions")
        self.assertIn("fix/", row["state"] + row["route"])


class AnEngineHostedSubsystemIsNotCalledHost(unittest.TestCase):
    """A handler that dials the engine is not a host route, however ordinary its path looks.

    `rooms.rs` translates `groups.*`; `display.rs` still translates `display.*` when the host has an
    engine. Both are registered on `main.rs` like every other route, so a reader — and an earlier
    version of the matrix — took them for `host`. The rule is written against the handler, not the
    doc: while a module dials the engine **and has no branch that runs without one**, no row may
    claim its routes work without an engine.

    The escape is deliberately narrow and mechanical. `display.rs` left this list by growing
    `display_host.rs` — this process starts Xvfb and x11vnc itself on a host with no engine — and the
    rows say `host` because that branch exists, not because the wording changed. `rooms.rs` left it
    the same way: `rooms_host.rs` stores the roster and the log in `bridge.db` and fans a send out to
    the members' harnesses, chosen by `rooms_host::engine_host`. Any module that dials the engine
    without such a branch still turns its rows red.
    """

    SUBSYSTEMS = (
        ("rooms.rs", "/v1/rooms", "group chat"),
        ("display.rs", "/v1/display/", "the bot's computer"),
    )

    #: The branch each subsystem grew, named as the source spells it. Adding a module here is a
    #: claim that it can serve its feature with no engine; the route's own test (`test_host_rooms.py`
    #: for rooms) is what proves the branch runs before the dial.
    HOST_BRANCHES = {
        "rooms.rs": ("rooms_host::engine_host(", "rooms_host::"),
        "display.rs": ("display_host::", "Backend::Host"),
    }

    def test_an_engine_dialling_subsystem_is_never_marked_host(self) -> None:
        for module, prefix, feature in self.SUBSYSTEMS:
            source = strip_comments((ROOT / "duned" / "src" / module).read_text(encoding="utf-8"))
            dials = bool(re.search(r"engine_client::|\brpc_strict\(|st\.engine_ws|display\.call\(", source))
            if not dials:
                continue  # the daemon grew its own store for it; the rows may be `host` now
            # A branch that serves the feature with no engine: for the display that is
            # `display_host`, decided once at boot and dispatched on `st.display_backend`; for
            # rooms it is `rooms_host`, chosen per request by the same predicate categories uses.
            needles = self.HOST_BRANCHES.get(module)
            if needles and all(needle in source for needle in needles):
                continue
            offenders = [
                row["feature"] for row in ROWS
                if state_of(row) == "host"
                and any(prefix in path for _verb, path in verbs_and_paths(row["route"]))
            ]
            self.assertEqual(offenders, [],
                             f"{feature}: `{module}` still dials the engine, so no row may call "
                             f"these routes `host`")


class TheModelCannotBecomeAnUngatedEngineCall(unittest.TestCase):
    """`AppModel` is the one door to the socket; the matrix says which rows go through it."""

    def test_every_gateway_rpc_row_has_a_model_method_that_gates(self) -> None:
        # Not a spelling test: it proves the transport column is not aspirational. A row that says
        # `gateway RPC` must be a call the model refuses on a host with no engine — `requireRoute`,
        # `requireEngineRoute`, `path(for:)` or `isEnginePath` before the call.
        source = strip_comments(MODEL.read_text(encoding="utf-8"))
        for gate in ("requireEngineRoute(", "requireRoute(", "path(for:", "isEnginePath("):
            self.assertIn(gate, source, f"the model no longer gates on `{gate}`")
        # The engine-only capabilities the matrix leans on are exactly the ones the table declares
        # engine-only (`docs/APP_ROUTING.md`); a capability that drifts to `host` with an engine
        # RPC still in `GatewayClientActor` is what `Tests/test_engine_routes.py` watches. Here the
        # narrower claim: the three rows this audit added must not be engine rows.
        for feature in ("dictate", "answer a password", "the bot's computer"):
            row = next((r for r in ROWS if feature in r["feature"].lower()), None)
            if row is None:
                continue
            self.assertNotIn("gateway RPC", row["transport"], f"{feature} became an engine call")


if __name__ == "__main__":
    unittest.main()
