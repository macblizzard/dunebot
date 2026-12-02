"""Two things a browser showed and the suite could not.

* the composer's `+` was an `<a>` to `/app/bots/{bot}/attachments`, so choosing a file meant leaving
  the conversation; it is a label over a hidden file input in its own form now, and the upload comes
  back to the page it was posted from;
* the rail printed the host's twelve-hex machine id beside the product name, where it reads as a
  version or a badge. It is a name only when the owner set one; the id lives in Settings ▸ Host name.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MOD = ROOT / "duned" / "src" / "web" / "mod.rs"
SETUP = ROOT / "duned" / "src" / "web" / "setup.rs"
ASSETS = ROOT / "duned" / "src" / "web" / "assets.rs"


class TheComposerOpensAPicker(unittest.TestCase):
    def setUp(self) -> None:
        self.mod = MOD.read_text()

    def test_the_plus_is_a_label_not_a_link(self) -> None:
        self.assertIn('label class="attach" for="attach-input"', self.mod)
        self.assertNotIn('a class="attach" href=', self.mod,
                         "a link navigates away from the conversation")

    def test_the_file_input_lives_outside_the_composer_form(self) -> None:
        # A form cannot nest inside another form; the picker has its own, beside it.
        self.assertIn('form id="attach-form"', self.mod)
        self.assertIn('enctype="multipart/form-data" class="attach-form"', self.mod)
        self.assertIn('input type="file" name="file" id="attach-input" required', self.mod)

    def test_the_upload_returns_to_the_page_it_came_from(self) -> None:
        self.assertIn('name="next" value={ "/app/bots/" (bot) }', self.mod)
        self.assertIn("safe_next", self.mod)

    def test_a_redirect_target_from_a_form_cannot_leave_this_app(self) -> None:
        # One guard, shared with the sign-in redirect: a form field is attacker-supplied text.
        self.assertEqual(self.mod.count("fn safe_next"), 1, "a second guard would drift from the first")
        guard = self.mod[self.mod.index("fn safe_next(") : self.mod.index("fn same_token(")]
        self.assertIn('path.starts_with("/app")', guard)
        self.assertIn('starts_with("//")', guard)
        self.assertIn('contains("://")', guard)
        self.assertIn("safe_next(next.as_deref())", self.mod)

    def test_the_browser_submits_the_upload_when_a_file_is_chosen(self) -> None:
        self.assertIn('input.id !== "attach-input"', ASSETS.read_text())
        self.assertIn('getElementById("attach-form")', ASSETS.read_text())


class TheRailDoesNotPrintTheMachineId(unittest.TestCase):
    def setUp(self) -> None:
        self.mod = MOD.read_text()

    def test_the_rail_draws_a_recorded_name_only(self) -> None:
        self.assertIn("recorded_host_name(web)", self.mod)
        self.assertIn("fn recorded_host_name", self.mod)

    def test_the_generated_id_is_not_the_fallback_in_the_rail(self) -> None:
        brand = self.mod[self.mod.index('div class="brandrow"') : self.mod.index('div class="brandrow"') + 1200]
        self.assertNotIn("(host_name(web))", brand,
                         "the fallback is a twelve-hex machine id, which is not a name")

    def test_settings_still_names_the_id(self) -> None:
        setup = SETUP.read_text()
        self.assertIn("let generated_id = setup::default_host_name();", setup)
        self.assertIn("this host's id is", setup)


if __name__ == "__main__":
    unittest.main()
