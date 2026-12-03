"""Group chats in the browser: the rail's section, a room's conversation, its three writes, unread.

The Mac and the phone have had rooms for a while; the browser app answered `GET /v1/rooms` on the
host and drew none of it. These tests pin the four things that closed the gap, against the source
that draws them and — when the daemon is built — against the routes themselves:

* the rail draws a **Group chats** section under the bots, and every row is the room's own name,
  its member count and its last line;
* opening a room is the bot conversation's shape: the host's log, a speaker on every answer, the
  owner's own line on the right, and the log tailed while it is read;
* a room is made, renamed and deleted through `crate::rooms`'s own value functions — the bodies of
  the `/v1/rooms` routes — and the delete is behind a question;
* unread is this browser's fact, kept in `localStorage` under the host and the room, and opening a
  room clears it.

The live case is the route test the brief asks for: it starts the built binary in a throwaway home
with two bots, signs in, creates a room through the form and asserts the page it lands on names the
room. It skips (never fails) when the binary has not been built.
"""

from __future__ import annotations

import http.client
import json
import pathlib
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.parse

from _daemon import DAEMON

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
ROOMS = WEB / "rooms.rs"
MOD = WEB / "mod.rs"
ASSETS = WEB / "assets.rs"
CSS = ROOT / "duned" / "assets" / "web" / "app.css"
BINARY = DAEMON / "target" / "debug" / "duned"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with `//` comments stripped, so a guard never matches its own prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


MODULE = code(read(MOD))
ROOMS_CODE = code(read(ROOMS))
ASSETS_CODE = read(ASSETS)
NAV = MODULE[MODULE.index("fn nav(") : MODULE.index("const GEAR")]


class TheRailDrawsTheGroupChats(unittest.TestCase):
    def test_the_rail_has_a_section_below_the_bots(self) -> None:
        self.assertIn("(rooms::rail_section(&rooms, active, section, folded, &faces))", NAV,
                      "the rail does not draw the rooms section")
        # Under the owner's groups, which is where the Mac's rooms sit relative to its bots.
        self.assertLess(NAV.index("for group in &roster.groups"), NAV.index("rooms::rail_section("),
                        "the rooms section is drawn above the bots")
        self.assertIn('section class="group group-rooms"', ROOMS_CODE)
        self.assertIn('"GROUP CHATS"', ROOMS_CODE)

    def test_a_row_is_the_name_the_member_count_and_the_last_line(self) -> None:
        section = ROOMS_CODE[ROOMS_CODE.index("pub(super) fn rail_section("):]
        self.assertIn("(room.name)", section, "the row does not draw the room's name")
        self.assertIn("(room.preview())", section, "the row does not draw the room's last line")
        # The header states the membership; the row's own subtitle is the last line.
        self.assertIn("fn membership(", ROOMS_CODE)
        self.assertIn('"{count} {noun} · {}"', ROOMS_CODE,
                      "the membership line does not count the bots")
        # Nothing is invented for a room nobody has spoken in.
        self.assertIn('"No messages yet"', ROOMS_CODE)

    def test_the_count_and_the_add_control_are_on_the_heading(self) -> None:
        self.assertIn('a class="group-add" href="/app/rooms/new"', ROOMS_CODE)
        self.assertIn("(rooms.len())", ROOMS_CODE)

    def test_a_room_row_carries_the_newest_sequence_number(self) -> None:
        # Unread is measured from this attribute, and only the script can measure it.
        self.assertIn("data-latest-seq=(room.latest)", ROOMS_CODE)
        self.assertIn("data-latest-seq", ASSETS_CODE, "nothing reads the row's newest sequence")


class TheRoomIsAConversation(unittest.TestCase):
    def test_the_route_renders_and_the_head_names_the_room(self) -> None:
        self.assertIn('.route("/app/rooms/{room}", get(rooms::page))', MODULE,
                      "no room page is wired")
        self.assertIn('h1 class="room-name" { (row.name) }', ROOMS_CODE,
                      "the room's own page does not name the room")
        self.assertIn("&row.name,", ROOMS_CODE, "the page's title is not the room's name")

    def test_the_log_is_the_hosts_own_read(self) -> None:
        # The page reads the same rows `GET /v1/rooms/{room}/log` serves, through the same function.
        self.assertIn("crate::rooms::log_value(", ROOMS_CODE)
        self.assertIn(".route(\"/app/rooms/{room}\", get(rooms::page))", MODULE)

    def test_sending_posts_to_the_rooms_own_route(self) -> None:
        self.assertIn('action={ "/app/rooms/" (room) "/send" }', ROOMS_CODE)
        self.assertIn('.route("/app/rooms/{room}/send", post(rooms::send))', MODULE)
        self.assertIn("crate::rooms::send_value(", ROOMS_CODE,
                      "the composer does not call the room's own send")

    def test_an_answer_names_its_speaker_and_the_owner_is_on_the_right(self) -> None:
        body = ROOMS_CODE[ROOMS_CODE.index("pub(super) fn render_event("):]
        self.assertIn('let who = if user { "you" } else { label };', body,
                      "a room's answer does not name the bot that said it")
        self.assertIn('if user { "bubble" } else { "body" }', body,
                      "the owner's line is not the bubble on the right")
        self.assertIn('"msg user"', body)

    def test_the_log_arrives_while_it_is_read(self) -> None:
        self.assertIn('.route("/app/rooms/{room}/events", get(rooms::events))', MODULE)
        self.assertIn('.event("room")', ROOMS_CODE)
        self.assertIn('.event("idle")', ROOMS_CODE)
        self.assertIn('.id(seq.to_string())', ROOMS_CODE,
                      "a reconnecting browser cannot resume where it stopped")
        self.assertIn('new EventSource(', ASSETS_CODE, "the page does not follow the room's log")
        self.assertIn("/app/rooms/\" + encodeURIComponent(room) + \"/events?since=\"", ASSETS_CODE)

    def test_a_line_that_arrives_is_words_not_markup(self) -> None:
        # The host renders markdown; the script only ever builds text nodes from a line. The page's
        # one `innerHTML` is the approval card the host itself rendered (`test_web_messages.py`).
        self.assertIn('body.textContent = line.text || "";', ASSETS_CODE,
                      "a streamed line is drawn as words, not parsed as markup")
        self.assertNotIn("payload.html", ASSETS_CODE)


class TheThreeWrites(unittest.TestCase):
    def test_create_names_the_hosts_own_verbs(self) -> None:
        self.assertIn('.route("/app/rooms", post(rooms::create))', MODULE)
        self.assertIn("crate::rooms::validated_members(", ROOMS_CODE,
                      "the browser does not run the host's own roster check")
        self.assertIn("crate::rooms::create_value(", ROOMS_CODE)
        self.assertIn("let members: Vec<crate::rooms::MemberIn>", ROOMS_CODE)
        self.assertIn('name={ "bot_" (bot.id) }', ROOMS_CODE, "the form cannot pick bots")

    def test_rename_is_on_the_rooms_own_header(self) -> None:
        self.assertIn('.route("/app/rooms/{room}/rename", post(rooms::rename))', MODULE)
        self.assertIn("crate::rooms::rename_value(", ROOMS_CODE)
        self.assertIn('action={ "/app/rooms/" (row.id) "/rename" }', ROOMS_CODE,
                      "rename is not on the room's header")

    def test_delete_asks_first_and_disbands(self) -> None:
        self.assertIn('.route("/app/rooms/{room}/delete", get(rooms::delete_confirm).post(rooms::delete))',
                      MODULE)
        self.assertIn("crate::rooms::disband_value(", ROOMS_CODE)
        confirm = ROOMS_CODE[ROOMS_CODE.index("pub(super) async fn delete_confirm("):]
        self.assertIn('input type="hidden" name="confirm" value="delete";', confirm,
                      "the delete has no confirm field")
        self.assertIn('if form.get("confirm").map(String::as_str) != Some("delete")', ROOMS_CODE,
                      "the delete does not require the confirmation")
        self.assertIn('href={ "/app/rooms/" (row.id) "/delete" }', ROOMS_CODE,
                      "delete is not on the room's header")

    def test_the_confirm_is_a_page_not_a_script(self) -> None:
        # The CSP allows no inline handler, so the question is a GET page, like a bot's delete.
        self.assertIn("pub(super) async fn delete_confirm(", ROOMS_CODE)
        self.assertIn("get(rooms::delete_confirm)", MODULE)


class UnreadIsThisBrowsersFact(unittest.TestCase):
    def test_the_key_names_the_room_and_the_host(self) -> None:
        self.assertIn('return "dunebot.room.seen." + host + "." + room;', ASSETS_CODE,
                      "the seen sequence is not keyed by room and host")
        self.assertIn('window.location.host', ASSETS_CODE)

    def test_the_seen_sequence_is_written_and_read(self) -> None:
        self.assertIn("window.localStorage.setItem(key(room), String(seq))", ASSETS_CODE,
                      "nothing records what this browser has seen")
        self.assertIn("window.localStorage.getItem(key(room))", ASSETS_CODE,
                      "nothing reads what this browser has seen")

    def test_a_row_past_what_was_seen_is_marked_and_opening_it_clears_it(self) -> None:
        self.assertIn('rows[r].setAttribute("data-unread", "1")', ASSETS_CODE,
                      "an unread room is not marked")
        # The room page marks the newest line it drew as seen, and every line the stream appends.
        self.assertIn('var thread = document.querySelector("[data-room-id]")', ASSETS_CODE)
        self.assertIn("markSeen(room, since)", ASSETS_CODE, "opening a room does not clear the mark")
        self.assertIn("markSeen(room, line.seq)", ASSETS_CODE,
                      "a line arriving while the room is open is left unread")
        self.assertIn(".row-unread", read(CSS))
        self.assertIn('data-unread="1"', read(CSS))


class TheBotConversationIsUntouched(unittest.TestCase):
    def test_the_bot_composer_still_posts_where_it_did(self) -> None:
        self.assertIn('form id="composer" method="post" action={ "/app/bots/" (bot) "/send" }',
                      MODULE, "the bot composer's route changed")
        self.assertIn('placeholder=(format!("Message {bot}…"))', MODULE)

    def test_the_drawer_and_its_one_button_are_where_they_were(self) -> None:
        self.assertEqual(MODULE.count('class="foot-btn drawer-btn"'), 1,
                         "the bot conversation gained or lost a drawer button")
        # The room's composer has its own, in the same place, so the phone drawer works there too.
        self.assertEqual(ROOMS_CODE.count('class="foot-btn drawer-btn"'), 1)
        self.assertIn('shell.setAttribute("data-drawer"', ASSETS_CODE,
                      "the drawer script was rewritten")

    def test_the_rail_fold_still_draws_faces_only(self) -> None:
        self.assertIn('if folded { "rail is-folded" } else { "rail" }', NAV)
        self.assertIn("@if !folded {", ROOMS_CODE, "the folded rail grew words")


# ---------------------------------------------------------------------------------------------
# The route test, on the real service
# ---------------------------------------------------------------------------------------------


def free_port() -> int:
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def wait_for(url_host: str, port: int, timeout: float = 20.0) -> None:
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            status, _, _ = request(port, "GET", "/v1/health")
            if status == 200:
                return
        except Exception:
            time.sleep(0.1)
    raise AssertionError(f"http://{url_host}:{port}/v1/health never answered")


def request(port: int, method: str, path: str, body: str | None = None,
            headers: dict | None = None) -> tuple[int, dict, str]:
    """One request, one response, no redirect following: a 303 is the answer to assert on."""
    conn = http.client.HTTPConnection("127.0.0.1", port, timeout=20)
    try:
        conn.request(method, path, body=body, headers=headers or {})
        response = conn.getresponse()
        text = response.read().decode("utf-8", "replace")
        return response.status, {k.lower(): v for k, v in response.getheaders()}, text
    finally:
        conn.close()


def csrf_of(page: str) -> str:
    marker = 'name="_csrf" value="'
    start = page.index(marker) + len(marker)
    return page[start : page.index('"', start)]


@unittest.skipUnless(BINARY.is_file(), "duned is not built (cargo build --bin duned)")
class TheRoomPageOverTheRealRoutes(unittest.TestCase):
    """A throwaway host, two bots, one room made through the form the page serves."""

    def setUp(self) -> None:
        self.home = tempfile.mkdtemp(prefix="duned-web-rooms-")
        for bot in ("aria", "cody"):
            harness = pathlib.Path(self.home) / "bots" / bot / "harness"
            harness.mkdir(parents=True)
            (harness / "workspace").mkdir()
            (harness / "binding.json").write_text('{"harness":"opencode"}', encoding="utf-8")
        self.port = free_port()
        self.engine_port = free_port()
        self.stub = subprocess.Popen(
            [sys.executable, str(pathlib.Path(__file__).with_name("_stub_engine.py")),
             str(self.engine_port)],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        env = {
            "DUNED_HOME": self.home,
            "DUNED_PORT": str(self.port),
            "DUNED_BIND": "127.0.0.1",
            "DUNED_BROWSER_PORT": str(free_port()),
            "DUNED_ENGINE_WS": f"ws://127.0.0.1:{self.engine_port}/api/ws",
            "PATH": "/usr/bin:/bin",
        }
        self.service = subprocess.Popen([str(BINARY)], env=env,
                                        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        wait_for("127.0.0.1", self.port)
        self.cookie = self.sign_in()

    def tearDown(self) -> None:
        for proc in (getattr(self, "service", None), getattr(self, "stub", None)):
            if proc and proc.poll() is None:
                proc.terminate()
                try:
                    proc.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    proc.kill()
        shutil.rmtree(self.home, ignore_errors=True)

    def sign_in(self) -> str:
        status, _, _ = request(
            self.port, "POST", "/v1/account/login",
            json.dumps({"username": "mo", "password": "a-good-password"}),
            {"Content-Type": "application/json"},
        )
        self.assertEqual(status, 200, "the first loopback sign-in creates the account")
        status, headers, _ = request(
            self.port, "POST", "/app/login",
            urllib.parse.urlencode({"username": "mo", "password": "a-good-password"}),
            {"Content-Type": "application/x-www-form-urlencoded"},
        )
        self.assertEqual(status, 303, "a password signs in to the web app")
        cookie = headers["set-cookie"].split(";")[0]
        self.assertIn("dune_web=", cookie)
        return cookie

    def page(self, path: str) -> str:
        status, _, body = request(self.port, "GET", path, headers={"Cookie": self.cookie})
        self.assertEqual(status, 200, f"{path} answered {status}: {body[:200]}")
        return body

    def form(self, path: str, fields: dict) -> tuple[int, dict, str]:
        return request(
            self.port, "POST", path, urllib.parse.urlencode(fields),
            {"Cookie": self.cookie, "Content-Type": "application/x-www-form-urlencoded"},
        )

    def test_a_room_renders_and_names_itself(self) -> None:
        new_page = self.page("/app/rooms/new")
        self.assertIn("New group chat", new_page)
        self.assertIn("aria", new_page)
        self.assertIn("cody", new_page)
        csrf = csrf_of(new_page)

        status, headers, _ = self.form(
            "/app/rooms",
            {"_csrf": csrf, "name": "Morning round", "bot_aria": "on", "bot_cody": "on"},
        )
        self.assertEqual(status, 303, "creating a group chat lands in it")
        landed = headers.get("location", "")
        self.assertTrue(landed.startswith("/app/rooms/"), landed)

        room_page = self.page(landed)
        self.assertIn("Morning round", room_page, "the room's page does not name the room")
        self.assertIn('class="room-name"', room_page)
        self.assertIn("2 bots", room_page)
        self.assertIn("data-room-id", room_page, "the page does not open its own log stream")
        self.assertIn('action="' + landed + '/send"', room_page,
                      "the composer does not post to the room's own route")

        # And it is in the rail, on the bots page, under its own heading.
        bots_page = self.page("/app/bots")
        self.assertIn('class="group group-rooms"', bots_page, "the rail draws no group chats section")
        self.assertIn("GROUP CHATS", bots_page)
        self.assertIn("Morning round", bots_page)

    def test_a_room_needs_two_bots(self) -> None:
        csrf = csrf_of(self.page("/app/rooms/new"))
        status, _, body = self.form(
            "/app/rooms", {"_csrf": csrf, "name": "Too small", "bot_aria": "on"}
        )
        self.assertEqual(status, 200, "a refusal re-renders the form")
        self.assertIn("2-6 bots", body, "the host's own sentence is not on the page")

    def test_delete_is_a_question_before_it_is_a_delete(self) -> None:
        csrf = csrf_of(self.page("/app/rooms/new"))
        _, headers, _ = self.form(
            "/app/rooms", {"_csrf": csrf, "name": "Short lived", "bot_aria": "on", "bot_cody": "on"}
        )
        room = headers["location"]
        asked = self.page(room + "/delete")
        self.assertIn("Delete Short lived?", asked, "the delete page does not name the room")
        self.assertIn('name="confirm" value="delete"', asked)
        # Without the confirmation the host refuses, and the room is still there.
        status, _, _ = self.form(room + "/delete", {"_csrf": csrf})
        self.assertEqual(status, 400)
        self.assertIn("Short lived", self.page(room))


if __name__ == "__main__":
    unittest.main()
