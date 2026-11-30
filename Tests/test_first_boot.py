"""First boot: the wizard exists once, on the one page, and never claims more than it did.

`duned/src/setup.rs` holds the record and the environment reading; `duned/src/web/setup.rs` holds the
page and its handlers; the Rust tests in both prove what they do when they run. This file pins the
properties that are about *what the code must never do*, which no unit test catches because the
failure is an absence:

* **The wizard is one screen with no script.** The page's CSP is `script-src 'self'`, and the rule for
  this app is that nothing inline runs. A wizard is exactly the kind of page somebody "just adds a
  little JS" to, so the absence is checked here.
* **The only form that creates the first owner is behind a CSRF token.** The wizard runs before a
  session exists, so its token is derived from a cookie it mints itself; a POST without that cookie,
  or with a token that does not match it, must change nothing.
* **It says what the LAN costs.** "This computer or my LAN" is a real option and the honest sentence
  is that the password is the whole perimeter. That sentence is the price of the option; removing it
  would make the page a sales pitch.
* **It never claims to have joined a tailnet.** The daemon cannot: `tailscale` is the sidecar's job.
  What the page may say is what the environment shows — sidecar running, key configured, or neither.
* **Every `/app` page is the wizard's while no user exists.** The gate is the single place that
  decides, and all three of its readers (the page macro, `/app`, `/app/login`) send an unset host to
  `/setup`. The Rust route tests walk the real URLs; this file keeps the shape that makes that true.
* **The wizard is gone for good after setup.** Both handlers refuse before they render, and the
  refusal is a `404`.

The Swift apps are not involved: this is entirely host-side, and no app build needs to change.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DUNED = ROOT / "duned" / "src"
SETUP = (DUNED / "setup.rs").read_text(encoding="utf-8")
WIZARD = (DUNED / "web" / "setup.rs").read_text(encoding="utf-8")
WEB = (DUNED / "web" / "mod.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")
CLI = (DUNED / "cli.rs").read_text(encoding="utf-8")
STORE = (DUNED / "store.rs").read_text(encoding="utf-8")
ACCOUNTS = (DUNED / "accounts.rs").read_text(encoding="utf-8")
ACCOUNTS_DOC = (ROOT / "docs" / "ACCOUNTS.md").read_text(encoding="utf-8")

#: The wizard's own page, from `fn render` to the end of the two choice blocks.
WIZARD_PAGE = WIZARD[WIZARD.index("fn render(") : WIZARD.index("fn tailnet_note(")]


def body_of(source: str, opening: str, closing: str) -> str:
    """The text between one marker and the next, both exclusive."""
    assert opening in source, f"{opening!r} is gone"
    tail = source.split(opening, 1)[1]
    assert closing in tail, f"{closing!r} did not follow {opening!r}"
    return tail.split(closing, 1)[0]


def prose(source: str) -> str:
    r"""The source with Rust string continuations and layout removed, so a sentence can be asserted.

    The copy in this app is written as string literals wrapped with a backslash at 100 columns; a
    test that matched raw source would fail on a re-wrap rather than on a change of meaning.
    """
    joined = re.sub(r"\\\n\s*", "", source)
    return re.sub(r"\s+", " ", joined)


class TheWizardIsOneScreenWithNoScript(unittest.TestCase):
    def test_the_page_has_no_inline_script_of_its_own(self) -> None:
        for source in (WIZARD, SETUP):
            for needle in ("<script", "javascript:", "onclick=", "onsubmit=", "onchange="):
                self.assertNotIn(
                    needle,
                    source,
                    f"the wizard must not carry {needle!r}: the CSP is script-src 'self' and the app's "
                    "rule is that nothing inline runs",
                )

    def test_it_uses_the_same_frame_and_stylesheet_as_the_rest_of_the_app(self) -> None:
        # The sign-in page's frame: one stylesheet from /app/assets, the brand mark, no second source.
        self.assertIn('shell_plain_with("Set up", None, body)', WIZARD)
        self.assertIn('src="/app/assets/mark.svg"', WIZARD_PAGE)
        self.assertNotIn("http://", WIZARD_PAGE)
        self.assertNotIn("https://", WIZARD_PAGE)

    def test_the_two_choices_are_radiobuttons_in_one_form(self) -> None:
        form = body_of(WIZARD_PAGE, 'form method="post" action="/setup"', 'button type="submit"')
        # The account fields, including the confirmation, are in the one form…
        for field in ("username", "password", "confirmation", "host_name"):
            self.assertIn(f'name="{field}"', form, f"the wizard needs {field!r}")
        self.assertIn('type="password" name="password"', form)
        self.assertIn('type="password" name="confirmation"', form)
        # …and the exposure radios are that form's, drawn by the one function it calls.
        self.assertIn("(choices(draft.exposure))", form)
        choices = body_of(WIZARD, "fn choices(selected: Exposure) -> Markup {", "\n}\n")
        self.assertEqual(choices.count('name="exposure"'), 2, "two choices, one control")
        self.assertIn('value="lan"', choices)
        self.assertIn('value="tailscale"', choices)
        self.assertIn('type="radio"', choices)


class TheWizardSaysWhatItCosts(unittest.TestCase):
    def test_the_lan_choice_names_the_price(self) -> None:
        # The sentence, not a paraphrase: this is the whole security story of the plain-HTTP option.
        page = prose(WIZARD)
        self.assertIn("the password is the whole perimeter", page)
        self.assertIn("No TLS, no client certificate, no second factor", page)
        self.assertIn("plain HTTP on port 8788", page)

    def test_the_account_note_names_the_only_recovery(self) -> None:
        page = prose(WIZARD)
        self.assertIn("This password is the only way in", page)
        self.assertIn("no email reset", page)
        self.assertIn("duned user reset", page)

    def test_tailscale_is_described_by_what_is_observable(self) -> None:
        page = prose(WIZARD)
        for sentence in (
            "The tailscale sidecar is running",
            "An auth key is configured, but the sidecar is not running here",
            "No tailnet is configured on this host",
        ):
            self.assertIn(sentence, page, f"the wizard lost the {sentence!r} branch")
        self.assertIn("This wizard cannot join a tailnet", page)

    def test_it_never_says_it_joined_one(self) -> None:
        for claim in (
            "has joined",
            "joined the tailnet",
            "configured Tailscale for you",
            "Tailscale is set up",
            "tailscale is now running",
        ):
            self.assertNotIn(claim, prose(WIZARD), f"the page must never claim {claim!r}")
            self.assertNotIn(claim, prose(SETUP))
        # And nothing starts a `tailscale` process from this binary: joining is the sidecar's job.
        # (The test module's own `std::process::id()` is after the marker and is not shipped code.)
        for source in (SETUP, WIZARD):
            shipped = source.split("#[cfg(test)]")[0]
            self.assertNotIn("Command::new", shipped)
            self.assertNotIn("std::process", shipped)
            self.assertNotIn("tailscale up", shipped)
            self.assertNotIn("tailscale login", shipped)

    def test_the_sidecar_is_detected_from_the_environment_only(self) -> None:
        # The three readings, each from a named variable — and no client, no socket, no join.
        self.assertIn("DUNED_TRUST_PROXY", SETUP)
        self.assertIn("TS_AUTHKEY", SETUP)
        for variable in ("DUNED_TAILNET_NAME", "TS_DNS_NAME", "TS_HOSTNAME", "DUNED_PUBLIC_HOST"):
            self.assertIn(variable, SETUP, f"the dns name may come from {variable}")
        # A name is only used when it really is one: a container id must not become a URL.
        self.assertIn("fn dns_name(", SETUP)
        self.assertIn("is_ascii_alphanumeric", SETUP)

    def test_the_chosen_mode_can_be_checked_against_what_runs(self) -> None:
        # `observed_at_setup` beside `exposure` is what makes "chosen Tailscale, sidecar not up"
        # a checkable statement rather than a claim.
        self.assertIn("observed_at_setup", SETUP)
        self.assertIn("pub observed: Exposure", SETUP)
        self.assertIn("fn matches_observation", SETUP)


class OnlyOneFormCreatesTheFirstOwnerAndItIsCSRFGuarded(unittest.TestCase):
    def test_the_form_carries_the_token(self) -> None:
        form = body_of(WIZARD_PAGE, 'form method="post" action="/setup"', 'button type="submit"')
        self.assertIn('input type="hidden" name="_csrf"', form)

    def test_the_token_is_bound_to_a_cookie_the_wizard_minted(self) -> None:
        # No session can exist yet, so the token is derived from the wizard's own cookie — the same
        # one-way derivation the rest of the app uses.
        self.assertIn("SETUP_COOKIE", WIZARD)
        self.assertIn("HttpOnly", WIZARD)
        self.assertIn("SameSite=Strict", WIZARD)
        self.assertIn("Path=/setup", WIZARD)
        self.assertIn("same_token(presented, &csrf_for(&cookie))", WIZARD)
        # A POST with no cookie is refused before anything is read from the form.
        submit = body_of(WIZARD, "pub(super) async fn submit(", "// One writer at a time")
        self.assertIn("cookie_value(&headers, SETUP_COOKIE) else", submit)
        self.assertIn("return stale_form();", submit)

    def test_the_password_never_goes_back_into_the_page(self) -> None:
        # The re-render carries a `Draft` with no password field at all.
        draft = body_of(WIZARD, "struct Draft {", "}")
        self.assertNotIn("password", draft.lower(), "the draft the page re-renders from has no password")
        self.assertTrue(draft.strip().startswith("username: String,"), draft)

    def test_one_writer_at_a_time(self) -> None:
        self.assertIn("first_boot: Mutex<()>", WEB)
        self.assertIn("web.first_boot.lock()", WIZARD)
        # And the check is repeated under the lock: two tabs cannot both find zero users.
        submit = body_of(WIZARD, "// One writer at a time", "setup::create_owner")
        self.assertIn("needs_setup", submit)

    def test_the_first_user_is_created_with_the_cli_validation_and_hashing(self) -> None:
        creator = body_of(SETUP, "pub fn create_owner(", "// ----")
        self.assertIn("accounts::valid_username", creator)
        self.assertIn("accounts::valid_password", creator)
        self.assertIn("accounts::hash_password", creator)
        self.assertIn("accounts::params_label", creator)
        self.assertIn("store.create_user", creator)
        # The one INSERT lives in `store.rs` (accounts guards check that); this module only calls it.
        self.assertNotIn("INSERT INTO users", SETUP)
        self.assertIn("INSERT INTO users", STORE)


class TheWizardIsGoneForGoodAfterSetup(unittest.TestCase):
    def test_both_handlers_refuse_before_they_render(self) -> None:
        guard = "if !setup::needs_setup(&web.app.store) { return settled();"
        # GET: the guard is the first statement, before the form is rendered.
        page = body_of(WIZARD, "pub(super) async fn page(", "let existing = cookie_value")
        self.assertIn(guard, prose(page), "the GET must refuse before it renders")
        # POST: the guard is the first statement, before the cookie, the token or the form is read.
        submit = body_of(WIZARD, "pub(super) async fn submit(", "// The token is bound")
        self.assertIn(guard, prose(submit), "the POST must refuse before it reads the form")

    def test_the_refusal_is_a_404(self) -> None:
        settled = body_of(WIZARD, "fn settled() -> Response {", "}")
        self.assertIn("super::not_found(", settled)
        self.assertIn("404", (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8"))

    def test_there_is_no_re_run_path(self) -> None:
        # Nothing deletes the setup record, and nothing reopens the wizard: the only writer is the
        # two forms on the wizard and the settings page.
        self.assertNotIn("forget_doc", WIZARD)
        self.assertNotIn("forget_doc(crate::setup::DOCUMENT_KEY", WEB)
        self.assertNotIn("DELETE FROM users", SETUP + WIZARD + WEB)
        # No flag, no query parameter and no environment variable brings it back.
        for flag in ("DUNED_REOPEN_SETUP", "DUNED_SETUP=1", "?force", "?rerun"):
            self.assertNotIn(flag, SETUP + WIZARD)


class EveryAppPageIsTheWizardsUntilSetupIsDone(unittest.TestCase):
    def test_the_gate_decides_in_one_place(self) -> None:
        gate = body_of(WEB, "fn gate(web: &Web, headers: &HeaderMap) -> Gate {", "}")
        self.assertIn("crate::setup::needs_setup(&web.app.store) => Gate::Unset", gate)

    def test_the_page_macro_and_both_entry_points_send_an_unset_host_to_setup(self) -> None:
        macro = body_of(WEB, "macro_rules! page_or_login {", "}\n")
        self.assertIn('Gate::Unset => return Redirect::to("/setup")', macro)
        # A host with no user is one where no code can be redeemed and no password can be checked,
        # so `/app` and the sign-in page send the browser to the wizard as well.
        # Named handlers, not a count: a page added later may legitimately carry the arm too, and
        # this guard is about these four doing it. Each body is taken by brace-walking, because a
        # `\n}\n` cut lands inside `login`'s match arms and reads as a missing line.
        def handler(name: str) -> str:
            start = WEB.index(f"async fn {name}(")
            depth, index = 0, WEB.index("{", start)
            while True:
                if WEB[index] == "{":
                    depth += 1
                elif WEB[index] == "}":
                    depth -= 1
                    if depth == 0:
                        return WEB[start:index]
                index += 1

        for entry in ("app_root", "login_page", "logout"):
            self.assertIn(
                'Gate::Unset => return Redirect::to("/setup")',
                handler(entry),
                f"`{entry}` must send an unset host to /setup",
            )

    def test_the_sign_in_post_cannot_bootstrap_the_first_owner_any_more(self) -> None:
        # Signing in is not a way to create the owner: with no user the POST is sent to the wizard,
        # and the handler never writes a `users` row itself.
        login = body_of(WEB, "async fn login(", "\n}\n")
        self.assertIn("crate::setup::needs_setup(&web.app.store)", login)
        self.assertIn('"/setup"', login)
        self.assertNotIn("create_user", login, "sign-in must not create the first account")

    def test_every_page_handler_takes_its_session_through_the_gate(self) -> None:
        # `page_or_login!` and `gate(` are the only two ways a page gets a session; every `pub(super)`
        # or private page handler in this module uses one of them. A new page that skipped both
        # would render without a session — this is the line that fails first.
        handlers = re.findall(r"async fn ([a-z_]+)_page\(", WIZARD)
        self.assertIn("settings", handlers, "the settings page exists")
        for name in handlers:
            fn = body_of(WIZARD, f"async fn {name}_page(", "\n}\n")
            self.assertTrue(
                "super::gate(" in fn or "page_or_login!" in fn,
                f"`{name}_page` does not consult the gate",
            )


class TheRecordIsWrittenAndReadBack(unittest.TestCase):
    def test_it_is_one_document_row_under_one_key(self) -> None:
        self.assertIn('pub const DOCUMENT_KEY: &str = "setup";', SETUP)
        self.assertIn("store.set_doc(DOCUMENT_KEY", SETUP)
        self.assertIn("store.doc_or(DOCUMENT_KEY", SETUP)
        # A read-back, so `save` returning true means the row is there.
        save = body_of(SETUP, "pub fn save(", "}")
        self.assertIn("load(store).as_ref() == Some(record)", save)

    def test_the_fields_the_docs_promise_are_the_fields_written(self) -> None:
        record = body_of(SETUP, "pub fn to_json(&self) -> Value {", "}")
        for field in ("exposure", "observed_at_setup", "host_name", "completed_at"):
            self.assertIn(field, record, f"the record must carry {field!r}")
        self.assertIn("tailnet_name", record)

    def test_a_half_written_record_is_not_a_setup(self) -> None:
        decoder = body_of(SETUP, "pub fn from_json(value: &Value) -> Option<Self> {", "\n    }\n")
        self.assertIn("valid_host_name(&host_name)", decoder)
        self.assertIn("Exposure::parse", decoder)

    def test_the_host_name_defaults_to_the_container_hostname(self) -> None:
        default = body_of(SETUP, "pub fn default_host_name() -> String {", "\n}\n")
        self.assertIn('from_env("HOSTNAME")', default)
        self.assertIn("DUNED_HOST_NAME", default)


class TheCommandLineStillWorksAndSaysWhenSetupIsPending(unittest.TestCase):
    def test_duned_user_add_is_untouched(self) -> None:
        add = body_of(ACCOUNTS, "crate::cli::UserCommand::Add", "crate::cli::UserCommand::Reset")
        self.assertIn("store.create_user", add)
        self.assertIn("created user {name:?}", add)

    def test_status_prints_one_line_that_setup_is_pending(self) -> None:
        self.assertIn("fn account_count(", CLI)
        self.assertIn("setup is pending", CLI)
        # Read-only: `status` must not create the database it is reporting on.
        reader = body_of(CLI, "fn account_count(", "\n}\n")
        self.assertIn("SQLITE_OPEN_READ_ONLY", reader)
        self.assertNotIn("Store::open", reader)

    def test_the_boot_line_names_the_wizard_and_the_cli(self) -> None:
        boot = body_of(MAIN, "if store.count_users() == 0 {", "\n    }")
        self.assertIn("/setup", boot)
        self.assertIn("duned user add", boot)
        # Still nothing created and still no password promised.
        self.assertNotIn("create_user", boot)
        for word in ("temporary password", "generated password"):
            self.assertNotIn(word, boot.lower())


class TheDocumentIsHonest(unittest.TestCase):
    def test_the_first_boot_section_exists_and_names_both_paths(self) -> None:
        self.assertIn("## 0. First boot", ACCOUNTS_DOC)
        section = body_of(ACCOUNTS_DOC, "## 0. First boot", "## 1. What is stored")
        for phrase in ("/setup", "duned user add", "the password is the whole perimeter", "TS_AUTHKEY"):
            self.assertIn(phrase, section, f"the First boot section does not mention {phrase!r}")

    def test_it_says_setup_is_where_the_first_user_is_created_now(self) -> None:
        self.assertIn("creates the account", ACCOUNTS_DOC)
        self.assertIn("the wizard is the only page that creates the first owner", ACCOUNTS_DOC)

    def test_it_says_there_is_no_supported_way_to_redo_it(self) -> None:
        self.assertIn("There is no supported way", ACCOUNTS_DOC)
        self.assertIn("duned user reset", ACCOUNTS_DOC)

    def test_it_names_what_the_wizard_writes(self) -> None:
        section = body_of(ACCOUNTS_DOC, "## 0. First boot", "## 1. What is stored")
        for field in ("exposure", "observed_at_setup", "host_name", "completed_at"):
            self.assertIn(field, section)


if __name__ == "__main__":
    unittest.main()
