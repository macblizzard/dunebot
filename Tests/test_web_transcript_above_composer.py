"""The transcript is never painted under the composer, and a send lands on its own message.

The owner's report, with a screenshot: *"when i write something to any bot, my message and the bots
response all goes below the compose box, whereas it should always come up above the compose box or
auto scroll above so that i dont have to scroll down everytime after writing something."* Two
defects, one of them layout and one of them the scroll:

* the scroll port reserved no room for the bar, so the newest row could be clipped at the port's
  bottom edge — which, with both surfaces the same canvas colour, reads as a row slid under the
  bar. The bar is not a constant height (a four-line draft is taller, the phone's home indicator
  adds a strip) so the room it takes is **measured** on the page and handed to the stylesheet;
* nothing put the view on the newest row when the page opened. A conversation is a plain post and a
  redirect (`form id="composer" … action="…/send"`), so the "optimistic row" is the row the server
  has already stored by the time the next page paints — the landing is what makes the owner's
  message and the reply beneath it visible without a hand scroll.

What each guard is worth:

* **the room comes from the bar's own box** — `app.js` measures the composer and writes
  `--composer-space`; the stylesheet adds it to the *scroll port's* bottom padding and scroll
  padding. A hard-coded height would clip the multi-line draft that caused the report;
* **the padding is on the scroller, never the page** — the page is a `100dvh` frame that never
  scrolls (`overflow: hidden`); padding on `body` would move nothing and add a scrollbar to the
  shell;
* **a landing, not a guess** — two frames after the script runs (measure, then move) and once more
  at `load`, because a face, an image or a `blocks.js` card lands after the first pass;
* **one follow in flight** — the Mac's `TranscriptTailFollow` in the browser: a chunk that arrives
  during a scroll is swallowed, and the scroll that lands takes one catch-up. Without it a streaming
  answer asks the browser for a smooth scroll per token;
* **the reader keeps the position** — growth follows only while `pinned`, and a wheel, a finger or
  an arrow key releases the follow, so scrolling up to read is never yanked away;
* **a re-measure on every change of shape** — a resize, the phone's visual viewport (its keyboard),
  the rail folding and the bar's own growth all re-measure, so no stale padding is left behind.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CSS = ROOT / "duned" / "assets" / "web" / "app.css"
MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
ROOMS = ROOT / "duned" / "src" / "web" / "rooms.rs"
ASSETS = ROOT / "duned" / "src" / "web" / "assets.rs"


def read(path: Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def block(css: str, selector: str) -> str:
    """The body of the first rule whose selector is exactly `selector`."""
    at = css.find(selector + " {")
    assert at >= 0, f"app.css has no `{selector}` rule"
    return css[at : css.index("}", at)]


def function_body(js: str, name: str) -> str:
    """The text of `function name(…) { … }`, brace-matched — the guards read one function."""
    at = js.index("function " + name + "(")
    depth = 0
    for i in range(js.index("{", at), len(js)):
        if js[i] == "{":
            depth += 1
        elif js[i] == "}":
            depth -= 1
            if depth == 0:
                return js[at : i + 1]
    raise AssertionError(f"`{name}` is not closed")


CSS_TEXT = read(CSS)
JS = read(ASSETS)


class TheTranscriptReservesTheBarsRoom(unittest.TestCase):
    def test_the_room_is_a_variable_with_a_zero_default(self) -> None:
        # The default is 0: a layout that already ends the port above the bar must not gain an empty
        # strip at the bottom of every conversation.
        self.assertIn("--composer-space:        0px;", CSS_TEXT)
        self.assertIn("--chat-pad:              20px;", CSS_TEXT)

    def test_the_scroll_port_pays_the_room_not_the_page(self) -> None:
        port = block(CSS_TEXT, ".chat-body")
        self.assertIn("overflow-y: auto", port, "the transcript is the scroller")
        self.assertIn("padding-bottom: var(--composer-space);", port,
                      "the port reserves the bar's measured room")
        self.assertIn("scroll-padding-bottom: calc(var(--composer-space) + var(--chat-pad));", port,
                      "a jump to a row lands above the bar, not under it")
        # The page is the frame that never scrolls; padding there would reserve nothing.
        self.assertNotIn("--composer-space", block(CSS_TEXT, "body"),
                         "`body` is not the scroller and must not carry the padding")
        self.assertEqual(CSS_TEXT.count("scroll-padding-bottom"), 1,
                         "the inset has one home, on the port that scrolls")
        self.assertNotIn("padding-bottom: var(--composer-space);", block(CSS_TEXT, ".main"),
                         "the frame reserves nothing: the port does")

    def test_the_reading_column_keeps_its_own_breath(self) -> None:
        inner = block(CSS_TEXT, ".chat-inner")
        self.assertIn("padding: 10px var(--reading-inset) var(--chat-pad);", inner,
                      "the last row keeps a gap from the port's edge, and the var is the one place")

    def test_the_bar_holds_the_phones_safe_area_at_every_width(self) -> None:
        # `viewport-fit=cover` means the page reaches the home indicator at any width, not only
        # under the phone's own media query.
        self.assertIn("env(safe-area-inset-bottom)", block(CSS_TEXT, ".composer"))

    def test_the_script_measures_the_bar_rather_than_guessing_it(self) -> None:
        reserve = function_body(JS, "reserveComposer")
        self.assertIn('document.querySelector(".composer")', JS, "the bar is the measured element")
        self.assertIn("composerBox.getBoundingClientRect()", reserve)
        self.assertIn("scroller.getBoundingClientRect()", reserve)
        # How much of the port the bar covers: its own height where it settles over the rows, and 0
        # where the layout already ends the port above it. A four-line draft measures taller than a
        # one-line one, which is exactly what a fixed constant got wrong.
        self.assertIn("Math.max(0, Math.round(port.bottom - bar.top))", reserve)
        self.assertIn('style.setProperty("--composer-space", space + "px")', reserve)

    def test_every_change_of_shape_re_measures(self) -> None:
        self.assertIn('watch(composerBox, function () {\n    reserveComposer();', JS,
                      "a draft that wraps to another line re-measures")
        self.assertIn("typeof window.ResizeObserver !== \"function\"", JS,
                      "the observer is used where the browser has one")
        self.assertIn('window.addEventListener("resize", function () {', JS)
        self.assertIn("window.visualViewport", JS,
                      "the phone's keyboard changes the visual viewport, not the window")
        self.assertIn("window.visualViewport.addEventListener(\"resize\"", JS)


class ASendLandsOnItsOwnMessage(unittest.TestCase):
    def test_the_page_opens_on_the_newest_row(self) -> None:
        landing = function_body(JS, "landOnNewest")
        self.assertIn("scroller.scrollTop = scroller.scrollHeight;", landing)
        # Two frames: the first gives the bar and the rows their real heights, the second moves.
        self.assertIn("window.requestAnimationFrame(function () { window.requestAnimationFrame(jump); });",
                      landing)

    def test_the_bot_page_lands_and_takes_a_second_look_after_load(self) -> None:
        self.assertIn("landOnNewest();", JS)
        self.assertIn('window.addEventListener("load", function () { if (pinned) followToEnd(false); });',
                      JS, "a face or a card that lands late must not push the newest row down again")

    def test_the_rooms_open_on_their_newest_line_too(self) -> None:
        # A room's log is the same shape of page and had no landing at all: it opened at its oldest
        # line, with the answer being written at the far end of a scroll.
        rooms = read(ASSETS)
        at = rooms.index('var thread = document.querySelector("[data-room-id]");')
        tail = rooms[at : at + 1600]
        self.assertIn("landOnNewest();", tail)

    def test_the_send_is_still_the_plain_post_and_the_landing_is_the_optimistic_row(self) -> None:
        # The arrival page already holds the owner's message: the host stores it before redirecting,
        # so what "optimistic" has to mean here is that the landing shows it, with the reply directly
        # beneath it — no second transport and no script-only form.
        markup = read(MOD)
        at = markup.index("fn composer_markup(")
        composer = markup[at : at + 6000]
        self.assertIn('form id="composer" method="post" action={ "/app/bots/" (bot) "/send" }', composer)
        self.assertNotIn("fetch(", composer, "the page does not become a second transport")
        # The browser's own restoration would fight the landing on a Back press.
        self.assertIn('window.history.scrollRestoration = "manual";', JS)

    def test_no_scroll_path_bypasses_the_one_rule(self) -> None:
        # One follow, one gate. A second scroll helper with a 160 px "close enough" tolerance is how
        # the transcript came to sit above its own newest row.
        self.assertNotIn("function scrollToEnd(", JS)
        self.assertNotIn("scrollToEnd(", JS)


class TheFollowIsOneAtATimeAndOnlyAtTheBottom(unittest.TestCase):
    def test_a_chunk_during_a_scroll_is_swallowed_and_one_catch_up_is_owed(self) -> None:
        follow = function_body(JS, "followToEnd")
        self.assertIn("if (following) {\n      owedFollow = true;\n      return;\n    }", follow)
        self.assertIn('scroller.scrollTo({ top: target, behavior: "smooth" });', follow)
        self.assertIn("if (owedFollow) {\n        owedFollow = false;\n        followToEnd(true);", follow)
        self.assertIn('scroller.addEventListener("scrollend", settle);', follow,
                      "the catch-up lands when the scroll does")
        self.assertIn("window.setTimeout(settle, 700);", follow,
                      "a browser without scrollend still settles, so a follow cannot wedge")

    def test_growth_does_not_yank_a_reader_who_scrolled_up(self) -> None:
        grown = function_body(JS, "contentGrew")
        self.assertIn("if (!pinned) return;", grown)
        self.assertIn('scroller.addEventListener("scroll", function () {', JS)
        self.assertIn("pinned = atBottom();", JS, "the scroll position decides, not a timer")
        self.assertIn("function atBottom() {\n    return distanceFromEnd() < 48;", JS,
                      "near-enough is not at the bottom any more")

    def test_the_reader_takes_the_position_back(self) -> None:
        release = function_body(JS, "releaseScroll")
        self.assertIn("following = false;", release)
        self.assertIn("owedFollow = false;", release)
        for gesture in ('"wheel"', '"touchstart"', '"pointerdown"'):
            self.assertIn(f"scroller.addEventListener({gesture}, releaseScroll", JS,
                          f"a {gesture} is the reader scrolling, and ends the follow")
        self.assertIn('event.key === "PageUp"', JS, "the keyboard scrolls too")

    def test_the_streamed_answer_asks_for_a_follow_and_the_stream_decides_with_keep(self) -> None:
        self.assertIn("var keep = atBottom();", JS)
        self.assertEqual(JS.count("if (keep) followToEnd(true);"), 2,
                         "the bot's turn and a room's line both gate on the reader being at the end")


if __name__ == "__main__":
    unittest.main()
