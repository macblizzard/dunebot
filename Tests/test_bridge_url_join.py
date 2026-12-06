"""The bridge's URL join must not double a slash, and the binding read must survive it if it does.

`bridgeURL` concatenated `base.absoluteString + "/" + path`. A base that already ended in `/` — which
a saved server address very often does — produced `https://host//v1/bots/{bot}`, a path no axum router
matches, so the read 404'd and the composer's pill drew its fallback word on a bot that plainly had a
model. Three builds chased the earlier layers of this; the join was the one nobody looked at.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
POINTER = ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift"


class TheJoinIsOneSlash(unittest.TestCase):
    def setUp(self) -> None:
        self.text = POINTER.read_text()

    def test_trailing_slashes_are_stripped(self) -> None:
        body = self.text.split("static func bridgeURL(_ base: URL, _ path: String) -> URL {", 1)[1]
        body = body.split("\n    }", 1)[0]
        self.assertIn("while root.hasSuffix(\"/\") { root.removeLast() }", body,
                      "a base ending in a slash still produces a doubled path")

    def test_the_path_still_loses_a_leading_slash(self) -> None:
        self.assertIn('let trimmed = path.hasPrefix("/") ? String(path.dropFirst()) : path',
                      self.text)

    def test_the_binding_read_has_a_component_built_fallback(self) -> None:
        body = self.text.split("public func botBinding(bot: String) async throws -> HostBotBinding {", 1)[1]
        # The body has braces of its own; cut at the next declaration instead.
        body = body.split("\n    /// `GET /v1/bots/{bot}/usage`", 1)[0]
        self.assertIn("appendingPathComponent(\"v1\")", body,
                      "the read has no second spelling, so one refused join is a permanent `Model`")

    def test_the_pill_asks_the_binding_before_the_catalogue(self) -> None:
        model = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text()
        load = model.split("private func loadModelLabel() async {", 1)[1]
        self.assertLess(load.index("client.botBinding(bot: botID)"),
                        load.index("modelCatalog(for: botID)"),
                        "the binding is the first answer, before the catalogue settles a default")
        self.assertNotIn("isEnginePath(", load,
                         "a host bot's pill must not consult the dead engine route table")


if __name__ == "__main__":
    unittest.main()
