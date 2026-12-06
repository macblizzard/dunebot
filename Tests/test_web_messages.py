"""The message row's three parity verbs: markdown, reactions, read-aloud and dictation.

`docs/WEB_PARITY.md` used to list these as honest differences from the Mac — the page drew a reply
as pre-wrapped text, offered no reaction and no voice. This file pins the three closures from the
source a reader can check without a daemon:

* **markdown is rendered on the host**, by `duned/src/web/markdown.rs`, with `maud`'s text
  interpolation escaping every value first — the page never parses a bot's string as markup;
* **the reaction set is the apps' own six**, in the apps' own order and with the apps' own names,
  read out of `Sources/DuneUI/QuickReactionRow.swift`, and every one fits the host registry's
  emoji cap — so the page cannot offer a reaction the host would refuse;
* **read aloud and dictation are gated on the browser's own APIs**: both controls are rendered
  `hidden`, and only the script's `speechSynthesis` / `SpeechRecognition` checks reveal them.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
WEB = ROOT / "duned" / "src" / "web"
MOD = WEB / "mod.rs"
MARKDOWN = WEB / "markdown.rs"
ASSETS = WEB / "assets.rs"
SWIFT = ROOT / "Sources" / "DuneUI" / "QuickReactionRow.swift"


def read(path: pathlib.Path) -> str:
    assert path.is_file(), f"{path} is missing"
    return path.read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


RAW = read(MOD)
MODULE = code(RAW)
MESSAGE = code(RAW[RAW.index("fn message_markup("):RAW.index("/// What a reply's card markers reduce to")])
COMPOSER = code(RAW[RAW.index("fn composer_markup("):RAW.index("fn message_markup(")])
_ASSETS = read(ASSETS)
#: The client script alone, between the Rust constant's opening `r#"` and its closing `"#;` — the
#: module around it talks *about* markup and is not code the browser runs.
JS = _ASSETS[_ASSETS.index('pub const JS: &str = r#"') + len('pub const JS: &str = r#"'):]
JS = JS[:JS.index('"#;')]
MARKDOWN_RS = code(read(MARKDOWN))
SWIFT_SOURCE = read(SWIFT)


def swift_reactions() -> list[tuple[str, str]]:
    """`ReactionEmoji.basic` and `ReactionEmoji.name`, read from the apps' own file."""
    basic = re.search(r"static let basic = \[(.*?)\]", SWIFT_SOURCE, re.S)
    assert basic, "QuickReactionRow.swift no longer declares ReactionEmoji.basic"
    emoji = re.findall(r'"([^"]+)"', basic.group(1))
    names = {}
    for glyph, name in re.findall(r'case "([^"]+)": return "([^"]+)"', SWIFT_SOURCE):
        names[glyph] = name
    return [(glyph, names.get(glyph, "React")) for glyph in emoji]


def web_reactions() -> list[tuple[str, str]]:
    block = re.search(r"const REACTIONS: \[\(&str, &str\); \d+\] = \[(.*?)\];", MODULE, re.S)
    assert block, "mod.rs no longer declares the page's REACTIONS"
    return re.findall(r'\("([^"]+)", "([^"]+)"\)', block.group(1))


class TheReactionSetIsTheApps(unittest.TestCase):
    def test_the_page_offers_the_apps_six_in_the_apps_order(self) -> None:
        self.assertEqual(web_reactions(), swift_reactions(),
                         "the web picker and the two apps must offer the same emoji, in one order")

    def test_every_offered_reaction_fits_the_hosts_emoji_cap(self) -> None:
        # `reactions.rs` caps an emoji at 8 UTF-8 bytes; a page that offered more would draw a
        # button the host refuses.
        for emoji, name in web_reactions():
            self.assertLessEqual(len(emoji.encode("utf-8")), 8, f"{name} is too long for the registry")

    def test_the_picker_is_a_plain_post_to_the_hosts_own_route(self) -> None:
        self.assertIn("details class=\"react\"", MESSAGE)
        self.assertIn('action={ "/app/bots/" (bot) "/react" }', MESSAGE)
        self.assertIn('name="emoji"', MESSAGE)
        self.assertIn('input type="hidden" name="message" value=(message_key)', MESSAGE)
        # The route writes through the registry the apps write through — no second store.
        self.assertIn("crate::reactions::plan_put(&body)", MODULE)
        self.assertIn(".record(&plan.bot", MODULE)
        self.assertIn("crate::harness_turn::publish_reaction(", MODULE)


class TheVoiceControlsAreGatedOnTheApi(unittest.TestCase):
    def test_both_controls_are_rendered_hidden(self) -> None:
        self.assertIn('data-action="speak" hidden[true]', MESSAGE,
                      "Read aloud is hidden until speechSynthesis is known to exist")
        self.assertIn('data-action="dictate" hidden[true]', COMPOSER,
                      "dictation is hidden until SpeechRecognition is known to exist")
        self.assertIn("[hidden] { display: none !important; }", read(ROOT / "duned" / "assets" / "web" / "app.css"),
                      "the boolean attribute must win over the controls' own display rules")

    def test_the_script_reveals_them_only_where_the_api_exists(self) -> None:
        self.assertIn('if (speech && typeof window.SpeechSynthesisUtterance === "function")', JS)
        self.assertIn("reads[i].hidden = false", JS)
        self.assertIn("window.SpeechRecognition || window.webkitSpeechRecognition", JS)
        self.assertIn("dictate.hidden = false", JS)
        # …and nothing is revealed outside those guards.
        self.assertNotIn("speakButton.hidden = false", JS)

    def test_it_uses_the_browsers_own_apis_and_no_voice_service(self) -> None:
        self.assertIn("window.speechSynthesis", JS)
        self.assertIn("new SpeechSynthesisUtterance(words)", JS)
        self.assertNotIn("MediaRecorder", JS)
        self.assertNotIn("http://", JS)
        self.assertNotIn("https://", JS)

    def test_dictation_types_into_the_composer_and_never_submits(self) -> None:
        self.assertIn("box.value = before + lead + text + tail + after", JS)
        self.assertIn('box.dispatchEvent(new Event("input", { bubbles: true }))', JS)
        self.assertIn('event.key === "Enter" && !event.shiftKey && !event.isComposing', JS)
        self.assertIn("composer.requestSubmit()", JS, "Enter still sends")


class TheMarkdownIsRenderedOnTheHost(unittest.TestCase):
    def test_the_module_is_compiled_in_and_used_by_the_transcript(self) -> None:
        self.assertIn("mod markdown;", MODULE)
        self.assertIn("markdown::render(&scan.prose)", MESSAGE)
        self.assertIn("markdown::render(&clamp.preview)", MESSAGE,
                      "the clamp's preview is rendered markdown too")

    def test_the_renderer_escapes_first_and_never_builds_markup_strings(self) -> None:
        # Every value that came from a message goes through maud's text interpolation; the only
        # `PreEscaped` is the copy glyph, which is a constant of the page's own.
        self.assertIn("(span.text)", MARKDOWN_RS)
        esc = [line for line in MARKDOWN_RS.splitlines() if "PreEscaped" in line]
        self.assertEqual(len(esc), 1, f"one constant icon, nothing else: {esc}")
        self.assertIn("PreEscaped(COPY)", esc[0])
        for forbidden in ["innerHTML", "outerHTML", "document.write", "format!(\"<"]:
            self.assertNotIn(forbidden, MARKDOWN_RS, f"markdown.rs uses {forbidden}")

    def test_the_script_never_parses_message_text_as_markup(self) -> None:
        # The page's one `innerHTML` is the approval card the *host itself* rendered and the script
        # fetched — never a message. A reply reaches the DOM as the server's escaped elements, and
        # the streaming text is appended as a text node.
        uses = [line.strip() for line in JS.splitlines() if "innerHTML" in line]
        self.assertEqual(uses, ["slot.innerHTML = html;"],
                         f"only the host's own approval card is parsed as markup: {uses}")
        self.assertIn("bubble.appendChild(document.createTextNode(event.text))", JS,
                      "streamed words are a text node, not markup")
        self.assertNotIn("insertAdjacentHTML", JS)


if __name__ == "__main__":
    unittest.main()
