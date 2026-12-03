"""A bot can be created, edited and deleted on a host with **no engine**, from the API and the browser.

The owner's report: a freshly installed container listed no bots and had no way to make one —
`POST /v1/bots` answered `405`, because bots came from the engine's profile registry and a container
has none. Swift does not build on this host and the Rust suite is the one that proves behaviour, so
this file guards the *wiring* that makes the behaviour reachable:

* the routes exist and sit behind the same bearer gate as the rest of `/v1`;
* the roster reads what a create writes, so a created bot is in the list the apps draw — with its
  harness and model, in the shape the roster already returned;
* the browser app's form posts to the create route, and its delete uses a confirm step that needs no
  JavaScript (the web app runs under a CSP with no inline script).

What this cannot see, and therefore what the Rust tests own: that a create really writes the binding,
that a duplicate is a 409, that an unknown driver is a 422 listing the others, that a delete removes
the home and the history, and that a delete is refused while a turn is running
(`duned/src/bot_admin.rs` unit tests, `duned/tests/bot_create.rs` end to end).
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
ADMIN = (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8")
INDEX = (ROOT / "duned" / "src" / "bots_index.rs").read_text(encoding="utf-8")
BINDING = (ROOT / "duned" / "src" / "harness" / "binding.rs").read_text(encoding="utf-8")
WEB = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def flat(source: str) -> str:
    """The source with runs of whitespace collapsed.

    A route registration is written across lines when the handler chain is long, and a guard that
    fails on that is a guard against formatting rather than against a missing route.
    """
    return re.sub(r"\s+", " ", source)


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (so one removed guard fails its own
    check instead of the import of this file)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheRoutesAreTheHosts(unittest.TestCase):
    def test_create_read_edit_delete_are_registered_on_v1(self):
        routes = flat(MAIN)
        self.assertRegex(
            routes,
            r'\.route\(\s*"/v1/bots",\s*get\(bots_index::list_bots\)\.post\(bot_admin::create_route\)',
        )
        self.assertRegex(
            routes,
            r'\.route\(\s*"/v1/bots/\{profile\}",\s*get\(bot_admin::read_route\)'
            r"\s*\.patch\(bot_admin::edit_route\)"
            r"\s*\.delete\(bot_admin::delete_route\)",
        )

    def test_every_lifecycle_route_is_behind_the_bearer_gate(self):
        for handler in (
            "pub async fn create_route",
            "pub async fn read_route",
            "pub async fn edit_route",
            "pub async fn delete_route",
        ):
            body = block(ADMIN, handler, "\n}")
            self.assertTrue(body, f"{handler} is gone")
            self.assertIn("require_device(&st, &headers)?", body, handler)

    def test_the_purge_route_is_untouched(self):
        # The engine bot's purge keeps its archive-first order; the new routes are additive.
        self.assertIn('"/v1/bots/{profile}/purge", post(bot_admin::purge)', flat(MAIN))
        purge = block(ADMIN, "pub async fn purge(", "\n}")
        self.assertIn("tar", purge)
        self.assertIn("PROTECTED.contains", purge)


class ACreatedBotIsInTheRoster(unittest.TestCase):
    def test_the_roster_is_built_from_the_bindings_a_create_writes(self):
        # The one predicate: a bot is harness-backed when it carries a binding file, and the roster
        # enumerates exactly those. A create that writes the same file is therefore listed.
        self.assertIn("binding::bound_bots(&st.home)", INDEX)
        self.assertIn("binding::load(home, bot)", INDEX)
        for key in ('"harness"', '"model"', '"persona"', '"bound"'):
            self.assertIn(key, INDEX, f"the roster row no longer carries {key}")

        create = block(ADMIN, "pub fn create(", "\n}\n")
        self.assertTrue(create, "the create function is gone")
        # The binding and the home are written by the one step the backup import shares, so an
        # imported bot is set up exactly as a created one.
        self.assertIn("write_binding_and_prepare(home, &name, &binding_file)", create)
        step = block(ADMIN, "pub(crate) fn write_binding_and_prepare(", "\n}\n")
        self.assertTrue(step, "the shared binding-and-prepare step is gone")
        self.assertIn("binding::write(home, name, binding_file)", step)
        self.assertIn("binding::harness_home(home, name)", step)
        # And the file a create writes is the file the roster tests for.
        self.assertIn("harness_home(dune_home, bot_id).join(BINDING_FILE).is_file()", BINDING)

    def test_a_create_has_no_model_unless_one_was_named(self):
        # "Leave the model unset so the driver decides" is a property of the written file: the
        # binding omits the key, and the config is only touched when there is a model to write.
        # The write happens in the step `create` shares with the backup import.
        create = block(ADMIN, "pub fn create(", "\n}\n")
        self.assertIn("model: model.clone()", create)
        step = block(ADMIN, "pub(crate) fn write_binding_and_prepare(", "\n}\n")
        self.assertIn("bound.apply_model()", step)
        self.assertIn('skip_serializing_if = "Option::is_none"', BINDING)

    def test_the_default_driver_is_probed_on_path_not_guessed(self):
        self.assertIn("pub fn installed_driver(", ADMIN)
        self.assertIn("std::env::split_paths(path)", ADMIN)
        self.assertIn("drivers::DRIVERS", ADMIN)
        create = block(ADMIN, "pub fn create(", "\n}\n")
        self.assertIn("resolve_driver(new.harness.as_deref(), path_env)", create)


class TheBrowserAppCanDoItToo(unittest.TestCase):
    def test_the_form_posts_to_the_create_route(self):
        self.assertIn('.route("/app/bots", get(bot_list).post(create_bot))', flat(WEB))
        page = block(WEB, "fn bot_list_page(", "\n}\n")
        self.assertTrue(page, "the bots page is gone")
        form = block(page, 'form method="post" action="/app/bots"', 'button type="submit"')
        self.assertTrue(form, "the new-bot form is gone")
        self.assertIn('input type="hidden" name="_csrf"', form)
        self.assertIn('name="name"', form)
        self.assertIn('name="harness"', form)
        self.assertIn('name="model"', form)
        self.assertIn('name="persona"', form)
        # No inline script, and no script event attribute: the app's CSP allows neither.
        for banned in ("<script", "onclick=", "onsubmit=", "javascript:"):
            self.assertNotIn(banned, page, f"{banned} is not allowed on the page")

    def test_the_form_uses_the_same_implementation_as_the_route(self):
        handler = block(WEB, "async fn create_bot(", "\n}\n")
        self.assertTrue(handler, "the create handler is gone")
        self.assertIn("crate::bot_admin::create(", handler)
        self.assertIn("Redirect::to(\"/app/bots\")", handler)
        self.assertIn("csrf_ok(&session, &form)", handler)

    def test_a_delete_has_a_confirm_step_without_javascript(self):
        self.assertIn(
            '.route("/app/bots/{bot}/delete", get(delete_confirm).post(delete_bot))', flat(WEB)
        )
        question = block(WEB, "async fn delete_confirm(", "\n}\n")
        self.assertTrue(question, "the delete confirm page is gone")
        self.assertIn('form method="post"', question)
        self.assertIn('input type="hidden" name="confirm" value="delete"', question)
        answer = block(WEB, "async fn delete_bot(", "\n}\n")
        self.assertIn('form.get("confirm").map(String::as_str) != Some("delete")', answer)
        self.assertIn("crate::bot_admin::delete(", answer)
        self.assertIn("csrf_ok(&session, &form)", answer)
        # A native `confirm()` would need JavaScript, which this app does not rely on.
        self.assertNotIn("window.confirm", WEB)

    def test_a_row_offers_the_delete_page(self):
        page = block(WEB, "fn bot_list_page(", "\n}\n")
        self.assertIn('"/app/bots/" (row.id) "/delete"', page)


class TheDocSaysHow(unittest.TestCase):
    def test_the_doc_has_a_fresh_container_section_with_both_ways(self):
        self.assertIn("## Creating the first bot on a fresh container", DOCS)
        section = block(DOCS, "## Creating the first bot on a fresh container", "\n## ")
        # The route, as a request an operator can copy: `-X POST …/v1/bots`.
        self.assertRegex(section, r"-X POST http://127\.0\.0\.1:\d+/v1/bots")
        self.assertIn("/app/bots", section)
        # The retired bridge's port must not creep back into a documented command.
        self.assertNotIn(":8787", section)
        self.assertIn(":8788", section)


if __name__ == "__main__":
    unittest.main()
