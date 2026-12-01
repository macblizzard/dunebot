"""The bot's computer is the host's own screen, and the app says so in the host's words.

The owner opened **Shared computer** on a host with no engine and got
`the host refused the screen (502): engine unreachable: IO error: Connection refused (os error 111)`
while the pane sat on *"asking the host about the screen…"*. Two separate faults, both source-level
facts nobody had asserted:

* the `/v1/display/*` routes only ever translated `display.*` to an engine that a harness-only host
  does not have, and
* when they did refuse, the sentence named a socket the owner does not own instead of the thing
  missing from the image.

So this file guards the two ends the Rust tests cannot see together:

* **the rows.** The four display rows in `docs/FEATURE_MATRIX.md` said `engineOnly`; they say `host`
  now, and the routes they name are the ones `main.rs` serves (including the new `input` row, so the
  route is not served without one);
* **the code behind them.** No screen route reaches the engine without a `Backend::Engine` arm
  around it, the refusal is one sentence that names the binaries and the install, and the input route
  and its RFB events exist;
* **the app.** `BotComputerPane` draws `status.blocker`, `BotComputerClient` keeps the host's
  `detail` verbatim, and `RequestOutcome.describe` prefers that sentence over its own generic ones —
  which is the difference between "the host refused the screen (502): engine unreachable" and
  "this host has no display: Xvfb and x11vnc are not installed — …".

Reads sources only: no Rust build, no Swift build, no daemon.
"""

from __future__ import annotations

import pathlib
import re
import unittest

from test_feature_matrix import matrix_rows, routes_in, state_of, verbs_and_paths

ROOT = pathlib.Path(__file__).resolve().parents[1]
MATRIX = ROOT / "docs" / "FEATURE_MATRIX.md"
MAIN = ROOT / "duned" / "src" / "main.rs"
DISPLAY = ROOT / "duned" / "src" / "display.rs"
HOST = ROOT / "duned" / "src" / "display_host.rs"
CONTAINER = ROOT / "duned" / "src" / "display_container.rs"
RFB = ROOT / "duned" / "src" / "rfb.rs"
CLIENT = ROOT / "Sources" / "DuneKit" / "BotComputer.swift"
OUTCOME = ROOT / "Sources" / "DuneKit" / "RequestOutcome.swift"
PANE = ROOT / "Sources" / "DuneUI" / "BotComputerPane.swift"


def comments_removed(source: str) -> str:
    """Code without comments — a sentence about the bug must not pass for the bug being fixed."""
    without_block = re.sub(r"/\*.*?\*/", "", source, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_block.splitlines())


def display_rows() -> list[dict[str, str]]:
    return [
        row
        for row in matrix_rows()
        if any(path.startswith("/v1/display/") for _verb, path in verbs_and_paths(row["route"]))
    ]


def block(source: str, marker: str) -> str:
    """The brace-balanced body of the item that starts at `marker` (a `fn`, a `var`, a `case`).

    Balance rather than line-matching: these bodies carry `match`, `if let` and closures, and a
    guard that stops at the first `}` would read half a function and pass on half a check.
    """
    start = source.index(marker)
    opening = source.index("{", start)
    depth = 0
    for index in range(opening, len(source)):
        character = source[index]
        if character == "{":
            depth += 1
        elif character == "}":
            depth -= 1
            if depth == 0:
                return source[start:index + 1]
    raise AssertionError(f"unbalanced braces after {marker!r}")


def code_before_tests(source: str) -> str:
    """A module without its `#[cfg(test)]` half: an assertion about production text must not be
    satisfied — or broken — by a test that mentions the same words."""
    cut = source.find("#[cfg(test)]")
    return source if cut < 0 else source[:cut]


class TheDisplayRowsAreHostRows(unittest.TestCase):
    """A row may only leave `engineOnly` when the route it names has a way without the engine."""

    def test_the_four_display_rows_say_host(self) -> None:
        rows = display_rows()
        self.assertGreaterEqual(len(rows), 4, "the bot's computer is four rows, not one")
        wrong = [(row["feature"], state_of(row)) for row in rows if state_of(row) != "host"]
        self.assertEqual(wrong, [], "no display row may stay engineOnly")

    def test_every_display_route_the_rows_name_is_registered(self) -> None:
        served = routes_in(MAIN)
        missing = [
            (row["feature"], verb, path)
            for row in display_rows()
            for verb, path in verbs_and_paths(row["route"])
            if path not in served or verb.lower() not in served[path]
        ]
        self.assertEqual(missing, [], "a row names a route the daemon does not serve")

    def test_the_input_route_has_a_row_of_its_own(self) -> None:
        named = {
            path
            for row in display_rows()
            for _verb, path in verbs_and_paths(row["route"])
        }
        self.assertIn("/v1/display/input", named, "a served route needs a row (test_feature_matrix's rule)")
        self.assertIn("/v1/display/input", routes_in(MAIN))


class NoScreenRouteNeedsAnEngine(unittest.TestCase):
    """`display.rs` may still translate `display.*` — but never without a host arm beside it."""

    def setUp(self) -> None:
        self.code = comments_removed(DISPLAY.read_text(encoding="utf-8"))

    def test_the_host_backend_serves_the_screen_routes(self) -> None:
        for call in ("display_host::status", "display_host::start", "display_host::mint_ticket",
                     "display_host::stop", "display_host::thumbnail", "display_host::lease",
                     "display_host::inject", "display_host::splice_viewer"):
            self.assertIn(call, self.code, f"{call} is how a host with no engine answers")

    def test_the_container_backend_is_chosen_not_sniffed(self) -> None:
        # `sandbox::active()` re-derived the backend per request from the environment; the daemon now
        # decides once at boot and every route reads that decision.
        self.assertNotIn("sandbox::active()", self.code)
        self.assertIn("Backend::Host", self.code)
        self.assertIn("Backend::Container", self.code)
        self.assertIn("Backend::Engine", self.code)

    def test_only_the_engine_arm_maps_an_engine_failure(self) -> None:
        # Every place the engine's failure becomes a 502 must be inside a handler that has already
        # established `Backend::Engine`; on the host arm the same route answers from Xvfb.
        offenders = [
            name
            for name in ("status", "thumbnail", "start", "stop", "observe", "lease", "input")
            if "engine_err_blocking" in (body := block(self.code, f"pub async fn {name}("))
            and "Backend::Engine" not in body
            and "Backend::Host" not in body
        ]
        self.assertEqual(offenders, [], "a 502 about the engine outside the arm that dials it")
        self.assertIn("engine_err_blocking", block(self.code, "pub async fn status("))

    def test_the_viewer_socket_splices_a_host_screen(self) -> None:
        body = block(self.code, "pub async fn display_ws(")
        self.assertIn("display_host::splice_viewer", body)
        self.assertIn("Backend::Host", body)


class TheRefusalNamesTheCauseAndTheInstall(unittest.TestCase):
    """The sentence the app shows when the image genuinely cannot start a screen."""

    def setUp(self) -> None:
        self.host = HOST.read_text(encoding="utf-8")
        self.code = code_before_tests(comments_removed(self.host))

    def test_the_refusal_is_one_sentence_with_the_install(self) -> None:
        body = block(self.code, "pub fn refusal(")
        self.assertIn("this host has no display", body)
        self.assertIn("not installed", body)
        self.assertIn("apk add xvfb x11vnc", body)
        self.assertIn("apt-get install xvfb x11vnc", body)

    def test_the_refusal_never_mentions_an_engine(self) -> None:
        # The exact string the owner was shown, and the reason it was useless on their host.
        for needle in ("engine unreachable", "engine refused", "engine timeout"):
            self.assertNotIn(needle, self.code)

    def test_the_refusal_is_a_single_sentence(self) -> None:
        body = block(self.code, "pub fn refusal(")
        literal = re.search(r'format!\(\s*"(.*?)",', body, re.S)
        self.assertIsNotNone(literal, "the sentence is a format! literal")
        sentence = literal.group(1)
        self.assertEqual(sentence.count(". "), 0, "one sentence, no full stop in the middle")

    def test_start_refuses_with_that_sentence_and_status_carries_it(self) -> None:
        self.assertIn("return Err(refusal(&absent))", block(self.code, "pub fn start("))
        status = block(self.code, "pub fn status(")
        self.assertIn("refusal(&absent)", status)
        self.assertIn('"blocker"', status)


class TheInputRouteSpeaksRfb(unittest.TestCase):
    """One pointer or key event, protocol-accurate, with no X client library in the image."""

    def test_the_route_takes_a_pointer_and_a_key(self) -> None:
        body = block(code_before_tests(comments_removed(HOST.read_text(encoding="utf-8"))), "pub fn parse(")
        self.assertIn('"pointer"', body)
        self.assertIn('"key"', body)
        self.assertIn("keysym_for", body)

    def test_a_click_is_press_then_release(self) -> None:
        body = block(code_before_tests(comments_removed(HOST.read_text(encoding="utf-8"))), "pub fn inject_on(")
        click = block(body, "if *click {")
        self.assertEqual(
            re.findall(r"viewer\.pointer\(([^)]*)\)", click),
            ["*x, *y, 0", "*x, *y, mask", "*x, *y, 0"],
            "a click is move, press, release — a held button is not a click",
        )

    def test_the_events_are_the_rfb_ones(self) -> None:
        rfb = code_before_tests(comments_removed(RFB.read_text(encoding="utf-8")))
        pointer = block(rfb, "pub fn pointer(")
        key = block(rfb, "pub fn key(")
        # PointerEvent: type 5, button mask, x, y — each big-endian u16.
        self.assertIn("event.push(5u8)", pointer)
        self.assertIn("x.to_be_bytes()", pointer)
        self.assertIn("y.to_be_bytes()", pointer)
        # KeyEvent: type 4, down flag, two padding bytes, then the keysym.
        self.assertIn("event.push(4u8)", key)
        self.assertIn("u8::from(pressed)", key)
        self.assertIn("keysym.to_be_bytes()", key)


class TheAppShowsTheHostsSentence(unittest.TestCase):
    """A generic client sentence where the host sent a specific one is the second half of the bug."""

    def test_the_pane_draws_the_blocker_the_host_sent(self) -> None:
        pane = PANE.read_text(encoding="utf-8")
        body = block(pane, "private var emptyText: String {")
        self.assertIn("status?.blocker", body)
        # …and the blocker wins over the generic "the screen is stopped" sentence.
        self.assertLess(
            body.index("blocker"),
            body.index("The screen is stopped"),
            "a host sentence must be shown before the app's own guess",
        )

    def test_the_client_keeps_the_detail_verbatim(self) -> None:
        client = CLIENT.read_text(encoding="utf-8")
        detail = block(client, "private static func detail(")
        self.assertIn('object["detail"] as? String', detail)
        start = client.index("case .rejected(")
        rejected = client[start:client.index("\n        case ", start)]
        self.assertIn("if let detail, !detail.isEmpty { return", rejected)

    def test_the_pane_reports_through_the_shared_describe(self) -> None:
        pane = PANE.read_text(encoding="utf-8")
        self.assertIn("RequestOutcome.describe(error)", block(pane, "private func report("))
        outcome = OUTCOME.read_text(encoding="utf-8")
        describe = block(outcome, "public static func describe(")
        # AURLError sentence must not come before the error's own description: the host's refusal
        # arrives as a LocalizedError, and a generic "Cannot reach the host" would hide it.
        self.assertLess(
            describe.index("let localized = error as? LocalizedError"),
            describe.index("return error.localizedDescription"),
        )

    def test_the_pane_has_no_generic_display_error_of_its_own(self) -> None:
        pane = PANE.read_text(encoding="utf-8")
        for generic in ("Cannot reach the host", "Something went wrong", "The screen is unavailable"):
            self.assertNotIn(generic, pane, f"the pane invents its own sentence: {generic}")


if __name__ == "__main__":
    unittest.main()
