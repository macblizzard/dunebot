"""A bot's message to another bot is drawn as prose, not as its markdown source.

The transport writes markdown verbatim (`tools/bot_mode_dm.py` only prepends the "Message from 🤖"
signature), so anything that renders bot-to-bot rows with a plain `Text` shows `**bold**` and `- item`
exactly as typed. Both shells did that until 2026-11-16.

The chrome of that row now lives in one place — `Sources/DuneUI/BotMessageRow.swift` — and each shell
hands it its own markdown view as the `words:` slot (the Mac's `MarkdownTextView`, the phone's
`MobileMarkdownText`). So the parse is pinned where each shell still performs it, and the attribution
is pinned on the shared row that draws it.
"""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MOBILE = (ROOT / "Apps" / "DuneMobile" / "Views" / "MobileTranscript.swift").read_text()
MAC = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptRowView.swift").read_text()
SHARED = (ROOT / "Sources" / "DuneUI" / "BotMessageRow.swift").read_text()


def shell_row(source: str) -> str:
    """The shell's `botMessageRow` — the function that builds the shared row."""
    return source.split("private func botMessageRow", 1)[1].split("private func replyBody", 1)[0]


class BothShellsRenderBotMessages(unittest.TestCase):
    def test_the_mobile_row_parses_markdown(self) -> None:
        row = shell_row(MOBILE)
        # The phone still parses into blocks itself — that is the whole reason the body is a slot
        # rather than shared — and the parsed view is what the shared row is handed.
        self.assertIn("IncrementalMarkdown.parse(markdownCache.sanitized(label.body))", row)
        self.assertIn("MobileMarkdownText(blocks:", row)
        self.assertIn("BotMessageRow(", row)
        self.assertIn("words: AnyView(", row)

    def test_the_mac_row_renders_markdown(self) -> None:
        self.assertIn("MarkdownTextView(text: label.body", MAC)
        self.assertIn("BotMessageRow(", shell_row(MAC))

    def test_neither_row_falls_back_to_plain_text(self) -> None:
        for name, source in (("mobile", MOBILE), ("mac", MAC), ("shared", SHARED)):
            self.assertNotIn("Text(label.body)", source,
                             f"the {name} bot-to-bot row would show the markdown source")

    def test_the_sender_attribution_survives(self) -> None:
        # Rendering the body as markdown must not cost the row its face, its name or the direction
        # it travelled: those are the reason the row is not a plain bubble. They are drawn once now,
        # in the shared row, and both shells hand it the parsed label and the peer.
        for element in ("label.headerTitle", "label.route", "BotAvatarView(identity: peer"):
            self.assertIn(element, SHARED, "the shared row lost an attribution element")
        for name, source in (("mobile", MOBILE), ("mac", MAC)):
            row = shell_row(source)
            self.assertIn("label: label,", row, name)
            self.assertIn("label.senderProfile", row, name)
            self.assertIn("peer: peer,", row, name)
