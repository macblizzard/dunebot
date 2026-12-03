"""Group chat works on a host with no engine.

The owner's report: on a host installed from `dunebot.app/install` — a *direct* host, no engine —
creating a group chat failed with

    the host refused the shared conversation (502): engine unreachable: IO error: Connection refused

`duned/src/rooms.rs` was a pure translator: all six routes called `engine_client::rpc(…, "groups.…")`
because the engine used to host rooms. A direct host has no engine, so every room verb dialled a
socket that was not there.

The fix is a branch, not a second API: an engine host keeps translating, and a direct host answers
from its own store (`rooms_host.rs`, `bridge.db`). Which one answers is `rooms_host::engine_host`
— the same question `/v1/categories` asks with `categories::engine_owns`.

These guards read the Rust sources (Swift and a live host are not available on every machine that
runs this suite) and pin the three things that would silently undo the fix:

* every room route consults `engine_host` **before** its first `rpc(` — a route that forgot is a
  route that dials the engine on a direct host, which is the original bug;
* the direct-host module has no engine client at all — if it can reach `rpc`, a direct host can be
  dragged back onto a socket that is not there;
* the six behaviours still exist on the direct side, so the branch cannot quietly become a route
  that answers `{}`.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
ROOMS = ROOT / "duned" / "src" / "rooms.rs"
ROOMS_HOST = ROOT / "duned" / "src" / "rooms_host.rs"
MAIN = ROOT / "duned" / "src" / "main.rs"

#: The route handlers and the direct-host function each must reach.
ROUTE_FUNCTIONS = {
    "list_rooms": "list",
    "create_room": "create",
    "room_log": "log",
    "send_room": "send",
    "rename_room": "rename",
    "disband_room": "disband",
}


def body_of(source: str, name: str) -> str:
    """The text of one `pub async fn name(…) { … }`, brace-balanced.

    A naive split on the next `pub async fn` would include the next function's header, which is
    exactly where `rpc(` lives for the route after this one — so the braces are counted.
    """
    marker = f"pub async fn {name}("
    start = source.index(marker)
    brace = source.index("{", start)
    depth = 0
    for index in range(brace, len(source)):
        if source[index] == "{":
            depth += 1
        elif source[index] == "}":
            depth -= 1
            if depth == 0:
                return source[brace:index + 1]
    raise AssertionError(f"unbalanced braces in {name}")


class DirectHostRoomsDoNotDialAnEngine(unittest.TestCase):
    def setUp(self) -> None:
        self.rooms = ROOMS.read_text(encoding="utf-8")
        self.host = ROOMS_HOST.read_text(encoding="utf-8") if ROOMS_HOST.exists() else ""

    def test_the_direct_host_module_exists(self) -> None:
        self.assertTrue(ROOMS_HOST.exists(), "rooms_host.rs is the direct host's rooms")
        self.assertIn("mod rooms_host;", MAIN.read_text(encoding="utf-8"))

    def test_the_direct_host_has_no_engine_client(self) -> None:
        # A direct host has no engine; if this module can call one, some path in it can dial one.
        # `engine_ws` is allowed: `engine_host` reads the address to *probe* it, which is the
        # question that decides whether the engine path may be taken at all.
        for forbidden in ("engine_client", "groups.create", "groups.send"):
            self.assertNotIn(
                forbidden,
                self.host,
                f"rooms_host.rs must not reach `{forbidden}` — it serves a host with no engine",
            )
        self.assertIn(
            "engine_probe",
            self.host,
            "engine_host must ask whether an engine is answering, not read a directory",
        )

    def test_every_room_route_branches_before_it_dials_the_engine(self) -> None:
        for route, direct in ROUTE_FUNCTIONS.items():
            with self.subTest(route=route):
                body = body_of(self.rooms, route)
                branch = "rooms_host::engine_host(&st)"
                self.assertIn(branch, body, f"{route} must ask which host it is on")
                if "rpc(" in body:
                    self.assertLess(
                        body.index(branch),
                        body.index("rpc("),
                        f"{route} must take the direct-host branch before it asks the engine",
                    )
                self.assertIn(
                    f"rooms_host::{direct}(",
                    body,
                    f"{route}'s direct half `rooms_host::{direct}` is missing",
                )

    def test_the_direct_half_keeps_every_behaviour(self) -> None:
        for direct in ROUTE_FUNCTIONS.values():
            with self.subTest(direct=direct):
                self.assertRegex(
                    self.host,
                    rf"pub async fn {direct}\(",
                    f"rooms_host::{direct} is the direct host's answer",
                )
        # The roster rules the host already answers, on both sides.
        self.assertIn("a group chat has", self.rooms)
        self.assertIn("a bot is in the list twice", self.rooms)
        self.assertIn("is not a bot on this host", self.host)

    def test_a_send_is_bounded_and_a_failure_is_written_down(self) -> None:
        # The whole send is bounded, and a bot that fails is a line in the log, never a silent skip.
        self.assertIn("ROOM_SEND_BUDGET", self.host)
        self.assertIn("message.system", self.host)
        self.assertRegex(
            self.host,
            re.compile(r"timeout\(\s*slice", re.S),
            "each member's turn is awaited under a timeout",
        )


if __name__ == "__main__":
    unittest.main()


def test_the_routines_path_answers_from_the_host_when_it_has_no_engine():
    """The apps ask `/v1/bots/{bot}/routines`; answering engine_only hid 33 rows on the owner's host."""
    routines = (ROOT / "duned" / "src" / "routines.rs").read_text(encoding="utf-8")
    start = routines.index("pub async fn list_routines")
    body = routines[start:start + 2600]
    assert "rooms_host::engine_host(&st)" in body, (
        "the per-bot routines path never asks whether this host has an engine"
    )
    assert "routines_host" in body and "snapshot()" in body, (
        "a host with its own scheduler does not answer from it"
    )


def test_the_app_asks_for_rooms_on_a_host_with_no_engine():
    """A direct host owns its rooms; skipping the call hid the owner's group chat on the Mac."""
    model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
    start = model.index("public func refreshRooms() async")
    body = model[start:start + 900]
    assert "guard enginePresence != .absent else { return }" not in body, (
        "the room list is still skipped whenever the host has no engine"
    )
    assert "client.rooms()" in body, "the app never asks the host for its rooms"
