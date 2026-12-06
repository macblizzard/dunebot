"""Notes are written in the layout the host actually has.

`bot_docs::profile_dir` looked only in `<engine home>/profiles/<bot>` — the layout of an engine-backed
host. A host installed from `dunebot.app/install` keeps every bot at `<state>/bots/<bot>`, so on the
default install **every note save answered 404 "no such bot"** and the app showed "the host refused the
shared conversation (404)". Reads hid it, because GET tolerates a file that is not there.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DOCS = ROOT / "duned" / "src" / "bot_docs.rs"


class BothLayoutsAreKnown(unittest.TestCase):
    def setUp(self) -> None:
        self.text = DOCS.read_text()

    def test_there_is_one_layout(self) -> None:
        self.assertNotIn('data_home.join("profiles")', self.text)

    def test_a_direct_host_falls_back_to_its_own_bot_directory(self) -> None:
        self.assertIn('st.home.join("bots").join(profile)', self.text,
                      "a direct host keeps bots under <state>/bots, not profiles/")

    def test_the_bot_directory_is_the_whole_answer(self) -> None:
        start = self.text.index("fn profile_dir")
        body = self.text[start : self.text.index("\n}\n", start)]
        self.assertIn('st.home.join("bots").join(profile)', body)

    def test_a_write_still_refuses_a_symlinked_note(self) -> None:
        self.assertIn("refusing to write through a symlink", self.text)


if __name__ == "__main__":
    unittest.main()
