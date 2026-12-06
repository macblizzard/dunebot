"""The feature matrix is a fact, not a wish: every row's route exists, and every route has a row.

A row-per-feature list cannot see the features that own a channel of their own, which is how three
of them broke the same way: the local-computer channel, the secure-entry card answer, and the
install that puts a bot's instructions on disk. Each had a route, an app control and no row anywhere
saying whether the two met.

`docs/FEATURE_MATRIX.md` is that row-per-feature inventory. This file is its guard, and it reads
sources only (Swift does not build on every host that runs the suite):

* **a `host` row names routes the router serves.** The route list is derived from
  `duned/src/main.rs` — the `Router::new()` chain, verbs and all — never from a hand list, so a
  route that is removed or renamed turns the row red instead of leaving the doc describing a
  daemon that no longer exists;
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
    "local-computer channel",
    "card answer",
    "web (server-rendered)",
    "client-only",
)

STATES = ("host", "MISSING", "impossible-in-browser", "client-only")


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
            "bridge HTTP": {"host", "MISSING"},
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
        # The row claims the install reaches every bot. Boot, `POST /v1/bots` and the backup import
        # all call `install_for_bot`, which asks the driver where that bot's skills live; the
        # shared root is still written for whoever reads it.
        row = self.row("install the instructions")
        source = strip_comments(SKILLS.read_text(encoding="utf-8"))
        self.assertEqual(state_of(row), "host")
        self.assertIn("install_for_bot(", source)
        self.assertIn("fn bot_targets(", source)
        self.assertIn("harness_skills_root(", source)


if __name__ == "__main__":
    unittest.main()
