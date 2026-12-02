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

    def test_the_engine_layout_is_still_the_first_answer(self) -> None:
        self.assertIn('st.engine_home.join("profiles").join(profile)', self.text)

    def test_a_direct_host_falls_back_to_its_own_bot_directory(self) -> None:
        self.assertIn('st.home.join("bots").join(profile)', self.text,
                      "a direct host keeps bots under <state>/bots, not profiles/")

    def test_the_fallback_is_chosen_by_existence_not_by_a_flag(self) -> None:
        start = self.text.index("fn profile_dir")
        body = self.text[start : self.text.index("\n}\n", start)]
        self.assertIn("if engine.is_dir()", body, "the first layout wins only when it is really there")

    def test_a_write_still_refuses_a_symlinked_note(self) -> None:
        self.assertIn("refusing to write through a symlink", self.text)


if __name__ == "__main__":
    unittest.main()
