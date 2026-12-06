"""A runtime session id is not news.

The host hands out a fresh *runtime* id every time a session is attached, and a launch used to
prefetch many. The transcript treated each announced id as "a session moved", so returning to a bot
resumed and re-painted it — reported as content shifting/jumping while scrolling his own messages.

`sessionAliases` maps runtime id → stored id, and the surviving guards pin that the recording path
uses it: an id the map knows is a conversation we already hold. The resume decision that compared a
raw announced id against the cached one went with the relay socket; what remains is the alias map
itself, applied at the event loop so no frame can arrive under a second name for one conversation.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
APPMODEL = REPO_ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"


class ARuntimeAliasIsNotASecondConversation(unittest.TestCase):
    def setUp(self) -> None:
        self.text = APPMODEL.read_text()

    def test_an_aliased_id_is_not_recorded_as_unseen(self) -> None:
        body = re.search(r"private func noteUnseen\(_\s*session: SessionID\)\s*\{(.*?)\n    \}", self.text, re.S)
        self.assertIsNotNone(body, "noteUnseen should still exist")
        self.assertIn(
            "sessionAliases[session] == nil",
            body.group(1),
            "an announced runtime id aliases a stored session we already know; recording it as unseen "
            "makes every return look like a moved conversation",
        )

    def test_announced_ids_are_canonicalised_at_the_event_loop(self) -> None:
        # The room for the bug is the raw id: a frame names a conversation through the one map, so
        # two runtime ids for one stored conversation cannot become two conversations.
        self.assertIn("let named = Self.resolveSession(session, aliases: sessionAliases)", self.text)
        self.assertIn("aliases[session] ?? session", self.text)
        self.assertNotIn("sessionAliases[announced]", self.text,
                         "the resume comparison that consumed a raw announced id is gone with the relay")


if __name__ == "__main__":
    unittest.main()
