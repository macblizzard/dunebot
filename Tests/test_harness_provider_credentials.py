"""The host's harness login: typed in an app, written where the CLI reads it, never anywhere else.

The owner's report was blunt: a harness bot could not answer until somebody opened a shell on the
host and ran `opencode auth login`, on a container he may never shell into. The answer is a
**host-global credential, one per driver** — the single OpenCode API login this machine has, used by
every bot that runs it — stored at `$DUNE_HOME/harness/<driver>/auth.json` (`0600`, the shape
`opencode` itself reads), with each bot's own path a symlink to it.

Swift does not build on this host and the Rust suite proves behaviour (`harness::credentials::tests`,
`tests/harness_providers.rs`, `web::tests::providers_page`). What this file guards is the wiring that
makes that behaviour reachable and the sentences that keep it honest:

* the routes exist, are host-scoped (no bot id), and sit behind the same bearer gate as `/v1`;
* the apps' sheet posts to those routes through `BotEventsClient`/`AppModel`, and masks the field;
* the web app's form has a password field, the CSRF stance every other write in it has, and no
  inline script;
* no code path in the daemon prints, logs or formats the key, and no answer type can hold it;
* the file is written atomically and owner-only, an existing entry is refused rather than
  overwritten silently, and every write is audited by name.
"""

from __future__ import annotations

import pathlib
import re
import unittest

from _daemon import DAEMON, ROOT

DUNED = DAEMON / "src"

CREDS = (DUNED / "harness" / "credentials.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")
AUDIT = (DUNED / "audit.rs").read_text(encoding="utf-8")
CLI = (DUNED / "cli.rs").read_text(encoding="utf-8")
BINDING = (DUNED / "harness" / "binding.rs").read_text(encoding="utf-8")
DRIVERS = (DUNED / "harness" / "drivers.rs").read_text(encoding="utf-8")
WEB = (DUNED / "web" / "mod.rs").read_text(encoding="utf-8")
HARNESS_UPDATE = (DUNED / "web" / "harness_update.rs").read_text(encoding="utf-8")
ASSETS = (DUNED / "web" / "assets.rs").read_text(encoding="utf-8")

CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODELS = (ROOT / "Sources" / "DuneKit" / "ProviderCredentials.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
MAC_SHEET = (ROOT / "Apps" / "DuneMac" / "Views" / "ProvidersSettingsTab.swift").read_text(
    encoding="utf-8"
)
MAC_SETTINGS = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(
    encoding="utf-8"
)
IOS_SHEET = (ROOT / "Apps" / "DuneMobile" / "Views" / "ProviderLoginsScreen.swift").read_text(
    encoding="utf-8"
)
IOS_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(
    encoding="utf-8"
)

DOCS = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def flat(source: str) -> str:
    """Whitespace collapsed: a route registered across lines is still a route."""
    return re.sub(r"\s+", " ", source)


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (so a removed guard fails its own test)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheRoutesAreTheHosts(unittest.TestCase):
    """Host-scoped, no bot id, behind the device gate."""

    def test_the_three_routes_are_registered_without_a_bot_in_the_path(self) -> None:
        routes = flat(MAIN)
        self.assertIn(
            '.route("/v1/harness/providers", get(harness::credentials::list_route))', routes
        )
        self.assertIn(
            '.route( "/v1/harness/{driver}/credentials", '
            "post(harness::credentials::set_route)"
            ".delete(harness::credentials::delete_all_route), )",
            routes,
        )
        self.assertIn(
            '.route( "/v1/harness/{driver}/credentials/{provider}", '
            "delete(harness::credentials::delete_route), )",
            routes,
        )
        # The correction that made this host-global: no `{bot}`/`{profile}` in any credential path.
        for path in re.findall(r'"/v1/harness[^"]*"', routes):
            self.assertNotIn("{bot}", path)
            self.assertNotIn("{profile}", path)

    def test_every_credential_route_is_behind_the_bearer_gate(self) -> None:
        for handler in (
            "pub async fn list_route",
            "pub async fn set_route",
            "pub async fn delete_all_route",
            "pub async fn delete_route",
        ):
            body = block(CREDS, handler, "\n}")
            self.assertTrue(body, f"{handler} is gone")
            self.assertIn("require_device(&st, &headers)?", body, handler)

    def test_the_storage_is_host_level_and_the_bots_point_at_it(self) -> None:
        # `$DUNE_HOME/harness/<driver>/auth.json` and nothing per bot.
        self.assertIn('pub const HOST_DIR: &str = "harness";', CREDS)
        self.assertIn('pub const AUTH_FILE: &str = "auth.json";', CREDS)
        self.assertIn("host_dir(dune_home).join(driver_id)", flat(CREDS))
        # A bot gets a symlink, never a copy: one login for every bot, or rotation is a per-bot write.
        self.assertIn("std::os::unix::fs::symlink(&target, &link_path)", CREDS)
        self.assertIn("credentials::link(&self.dune_home, &self.harness_home, self.driver)", BINDING)
        # The driver table says where each CLI reads it, relative to its own home.
        self.assertIn("pub auth_file: Option<&'static str>", DRIVERS)
        self.assertIn('auth_file: Some(".local/share/opencode/auth.json")', DRIVERS)


class TheKeyNeverLeavesTheDaemon(unittest.TestCase):
    """No log line, no format string and no answer type can carry the value."""

    def test_no_answer_type_has_a_key_field(self) -> None:
        # Every type a route can serialise: none of them has a field for the value, and the three
        # that describe one login speak in masks.
        for name in ("struct Entry", "struct Report", "struct Check", "struct DriverView"):
            body = block(CREDS, name, "\n}")
            self.assertTrue(body, name)
            self.assertIsNone(
                re.search(r"\bpub key\b|\bpub\s+key:", body), f"{name} can hold a key: {body}"
            )
        for name in ("struct Entry", "struct Report"):
            self.assertIn("mask", block(CREDS, name, "\n}"), name)
        self.assertIn("pub providers: Vec<Entry>", block(CREDS, "struct DriverView", "\n}"))

    def test_the_only_key_interpolation_is_the_json_that_is_written(self) -> None:
        # `{"type": "api", "key": key}` is the file the CLI reads — the one place the value is
        # serialised. A *string literal* that interpolates `key` anywhere else is a leak. The test
        # module is skipped: it builds an echoed line on purpose, to prove the scrubber removes it.
        production = CREDS.split("#[cfg(test)]")[0]
        literals = re.findall(r'"[^"\n]*\{key\}[^"\n]*"', production)
        self.assertEqual(literals, [], f"a message interpolated the key: {literals}")
        self.assertEqual(CREDS.count('json!({"type": "api", "key": key})'), 1)

    def test_nothing_prints_the_key(self) -> None:
        for match in re.finditer(r"(?:println|eprintln|print|log::\w+|tracing::\w+)!", CREDS):
            # The statement, not just the line: a formatted call is often wrapped.
            tail = CREDS[match.start() : match.start() + 400]
            statement = tail.split(";", 1)[0]
            self.assertIsNone(
                re.search(r"\{key\}|mask\(key\)|\bkey\.as_str\(\)|,\s*key\s*\)", statement),
                f"a print statement names the key: {statement}",
            )

    def test_the_drivers_message_is_scrubbed_before_it_is_returned(self) -> None:
        # A CLI that prints its config to stderr must not put the key in our answer.
        self.assertIn("pub fn redact(", CREDS)
        self.assertIn("let tail = redact(&stderr.join(\" | \"), &secrets);", CREDS)
        self.assertIn("stored_secrets(&path)", CREDS)

    def test_every_write_and_delete_is_audited_by_name(self) -> None:
        for event in ("harness.credential_set", "harness.credential_removed"):
            self.assertIn(f'"{event}"', AUDIT, f"{event} is not in the closed audit set")
        # The routes audit with the driver and the provider id, and pass nothing else.
        for handler, event in (
            ("pub async fn set_route", "harness.credential_set"),
            ("pub async fn delete_all_route", "harness.credential_removed"),
            ("pub async fn delete_route", "harness.credential_removed"),
        ):
            body = block(CREDS, handler, "\n}")
            self.assertIn(event, body, handler)
        # `audit(...)` takes names: a call that mentions the key would be the leak by construction.
        for call in re.findall(r"audit\((?:[^()]|\([^()]*\))*\)", CREDS):
            self.assertNotIn("key", call, call)

    def test_the_web_page_audits_too(self) -> None:
        self.assertIn("fn audit(&self, session: &Session, event: &str", WEB)
        for event in ('"harness.credential_set"', '"harness.credential_removed"'):
            self.assertIn(event, WEB, "the browser's writes are in the same audit stream")


class TheFileIsPrivateAndAtomic(unittest.TestCase):
    def test_the_write_is_atomic_and_owner_only_from_creation(self) -> None:
        body = block(CREDS, "fn write_private(", "\n}\n")
        self.assertTrue(body)
        # 0600 on `open`, not a chmod after the write: no window with a looser mode.
        self.assertIn(".mode(0o600)", body)
        self.assertIn("Permissions::from_mode(0o600)", body)
        self.assertIn("file.sync_all()", body)
        self.assertIn("std::fs::rename(&temp, path)", body)
        self.assertLess(body.index(".mode(0o600)"), body.index("std::fs::rename(&temp, path)"))

    def test_a_second_entry_for_the_same_provider_is_refused_not_overwritten(self) -> None:
        self.assertIn("if object.contains_key(provider) && !replace", CREDS)
        self.assertIn('"credential_exists"', CREDS)
        # And the default is the safe one on the wire.
        self.assertIn("pub replace: bool", CREDS)
        self.assertIn("#[serde(default)]\n    pub replace: bool", CREDS)

    def test_an_unparsable_file_is_left_alone(self) -> None:
        self.assertIn('"credentials_unparsable"', CREDS)
        self.assertIn("it is left untouched rather than overwritten", CREDS)

    def test_the_key_has_a_ceiling_and_a_provider_is_a_slug(self) -> None:
        self.assertIn("pub const MAX_KEY_BYTES: usize = 16 * 1024;", CREDS)
        self.assertIn("pub const MAX_PROVIDER_CHARS: usize = 64;", CREDS)
        self.assertIn('"invalid_key"', CREDS)
        self.assertIn('"invalid_provider"', CREDS)
        # Refusals are 422s.
        self.assertIn("fn unprocessable(", CREDS)
        self.assertIn("422", CREDS)

    def test_a_refusal_never_echoes_what_was_sent(self) -> None:
        # Neither the driver id nor the provider value is quoted back: both fields are somewhere a
        # key can end up by mistake.
        driver_error = block(CREDS, "pub fn driver(id: &str)", "\n}\n")
        self.assertNotIn("{id}", driver_error)
        provider_error = block(CREDS, "fn check_provider(", "\n}\n")
        self.assertNotIn("{provider}", provider_error)
        # The body parser's own message is never repeated either.
        self.assertIn('"body must be a JSON object with `provider` and `key`"', CREDS)

    def test_the_mask_keeps_four_characters_and_a_short_key_none(self) -> None:
        self.assertIn("pub fn mask(key: &str) -> String", CREDS)
        self.assertIn("MASK_TAIL_MIN", CREDS)
        self.assertIn('pub const MASK_FIXED: &str = "••••";', CREDS)


class TheOperatorCanDoItFromAShell(unittest.TestCase):
    def test_duned_auth_set_list_rm_reads_the_key_from_stdin(self) -> None:
        self.assertIn("Auth(AuthCommand)", CLI)
        for arm in ("Set { driver: String", "List { json: bool }", "Remove { driver: String"):
            self.assertIn(arm, CLI, arm)
        # One implementation of echo-off input, shared with `duned user`.
        self.assertIn("crate::accounts::read_secret", CREDS)
        self.assertIn("pub(crate) fn read_secret", (DUNED / "accounts.rs").read_text(encoding="utf-8"))
        # The key is not a flag: `set` refuses a third argument without echoing it.
        self.assertIn("the key is read from stdin or a prompt, never from an argument", CLI)
        # And it is dispatched, not just parsed.
        self.assertIn("harness::credentials::run_auth(&home, &command).await", MAIN)

    def test_the_cli_runs_the_same_check_and_prints_only_a_mask(self) -> None:
        body = block(CREDS, "pub async fn run_auth(", "\n// ---")
        self.assertTrue(body)
        self.assertIn("verify(home, driver).await", body)
        self.assertIn("entry.mask", body)
        self.assertIsNone(re.search(r"println!\([^;]*\{key\}", body), "the CLI printed the key")


class TheAppsEnterIt(unittest.TestCase):
    """The apps' half of the same contract, against `GET /v1/providers` and its four verbs."""

    def test_the_client_speaks_the_harness_routes(self) -> None:
        # The route family is `/v1/providers`, not the old `/v1/harness/{driver}/credentials`:
        # one list of three drivers, one login flow per driver, one key per provider.
        for needle in (
            'appendingPathComponent("providers")',
            "public func providerCredentials() async throws -> [ProviderDriver]",
            "public func startHarnessLogin(driver: String) async throws -> HarnessLoginTicket",
            "public func harnessLoginStatus(driver: String, loginID: String) async throws -> HarnessLoginStatus",
            "public func cancelHarnessLogin(driver: String) async throws",
            "public func setHarnessProviderKey(driver: String, provider: String",
            "public func deleteHarnessProviderKey(driver: String, provider: String)",
            '"key": key',
        ):
            self.assertIn(needle, CLIENT, needle)
        # The value travels in a body, never the query string.
        self.assertNotIn("?key=", CLIENT)

    def test_an_older_host_degrades_honestly(self) -> None:
        self.assertIn("case providersUnavailable", CLIENT)
        self.assertIn("does not take harness logins from an app yet", CLIENT)
        self.assertIn("case 404, 405:", CLIENT)
        for source in (MAC_SHEET, IOS_SHEET):
            self.assertIn(".providersUnavailable", source)

    def test_the_model_wires_it_and_holds_no_value(self) -> None:
        for method in (
            "public func providerCredentials() async throws -> [ProviderDriver]",
            "public func startHarnessLogin(driver: String) async throws -> HarnessLoginTicket",
            "public func setHarnessProviderKey(driver: String, provider: String",
            "public func deleteHarnessProviderKey(driver: String, provider: String) async throws -> Bool",
        ):
            self.assertIn(method, MODEL, method)
        self.assertIn("try await botEvents.setHarnessProviderKey(", MODEL)

    def test_both_sheets_mask_the_field_and_clear_it(self) -> None:
        for name, source in (("Mac", MAC_SHEET), ("iPhone", IOS_SHEET)):
            self.assertIn("SecureField(", source, f"{name}: the key field must be masked")
            self.assertIn('key = ""', source, f"{name}: the value stays in the field")
            self.assertIn("model.setHarnessProviderKey(", source, name)
            # Never a published property, never a log line, never a chat message.
            for banned in ("@Published var key", "ClientLog", "print(", "announce("):
                self.assertNotIn(banned, source, f"{name}: {banned}")

    def test_the_masked_list_only_renders_a_mask(self) -> None:
        self.assertIn("public let mask: String", MODELS)
        self.assertIsNone(re.search(r"public let key\b", MODELS), "the model can hold a key")
        for source in (MAC_SHEET, IOS_SHEET):
            self.assertIn("credential.mask", source)

    def test_settings_reach_it_from_the_host_level_not_a_bot(self) -> None:
        self.assertIn("ProvidersSettingsTab(store: store)", MAC_SETTINGS)
        self.assertIn("ProviderLoginsScreen(model: model)", IOS_SETTINGS)
        # Not inside the bot's settings sheet: the login is the host's. The bot's sheet names its
        # harness and nothing about a credential.
        mac_bot_sheet = (ROOT / "Apps" / "DuneMac" / "Views" / "MacBotSettingsSheet.swift").read_text(
            encoding="utf-8"
        )
        self.assertNotIn("ProviderCredential", mac_bot_sheet)
        ios_bot_sheet = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotSettingsDoor.swift").read_text(
            encoding="utf-8"
        )
        self.assertNotIn("ProviderCredential", ios_bot_sheet)


class TheWebAppEntersIt(unittest.TestCase):
    def test_the_page_has_a_password_field_and_the_csrf_stance(self) -> None:
        self.assertIn('type="password" name="key"', WEB)
        self.assertIn('action="/app/providers"', WEB)
        self.assertIn('action="/app/providers/delete"', WEB)
        body = block(WEB, "fn providers_page_body(", "\n/// `POST /app/providers`")
        self.assertTrue(body)
        self.assertIn("name=\"_csrf\"", body)
        self.assertIn("(session.csrf)", body)
        self.assertIn('input type="hidden" name="_csrf"', flat(body))

    def test_the_page_has_no_inline_script(self) -> None:
        body = block(WEB, "fn providers_page_body(", "\n/// `POST /app/providers`")
        self.assertNotIn("<script", body)
        for attribute in ("onclick=", "onsubmit=", "onchange=", "javascript:"):
            self.assertNotIn(attribute, body, attribute)

    def test_both_form_handlers_check_the_token_before_writing(self) -> None:
        for handler in ("async fn set_provider(", "async fn delete_provider("):
            body = block(WEB, handler, "\n}")
            self.assertTrue(body, handler)
            self.assertIn("if !csrf_ok(&session, &form)", body, handler)


class TheDocsSayWhereItLives(unittest.TestCase):
    def test_the_harness_doc_describes_the_host_credential(self) -> None:
        section = block(DOCS, "## Provider logins", "\n## ")
        self.assertTrue(section, "docs/HARNESS.md has no provider-login section")
        self.assertIn("harness/opencode/auth.json", section)
        self.assertIn("0600", section)
        self.assertIn("every bot", section)
        self.assertIn("duned auth set", section)
        # What a host owner can and cannot recover: the file is theirs, and a mask is not enough.
        self.assertIn("What a host owner", section)


class TheWebAppDrawsTheVersionBoard(unittest.TestCase):
    """The same board the apps read, on the harness-login page, with one update verb per row."""

    def test_the_three_browser_routes_exist_and_are_the_hosts_work(self) -> None:
        routes = flat(WEB)
        self.assertIn('.route("/app/harness", get(harness_update::board))', routes)
        self.assertIn('"/app/harness/{driver}/update"', routes)
        self.assertIn("post(harness_update::start)", routes)
        self.assertIn('"/app/harness/{driver}/update/{job}"', routes)
        self.assertIn("get(harness_update::job)", routes)
        # The board's rows and the install are the host's own functions, not a second copy.
        self.assertIn("crate::harness::update::rows(", WEB)
        self.assertIn("update::start(&driver)", HARNESS_UPDATE)
        self.assertIn("update::read_job(&driver, &job)", HARNESS_UPDATE)

    def test_the_page_draws_the_version_pin_and_marker_and_gates_the_button(self) -> None:
        versions = block(HARNESS_UPDATE, "pub(super) fn versions(", "\n}\n")
        self.assertTrue(versions)
        # The installed number and the image's pin share one line, and the number is the normalised
        # one — a `v` is never prefixed to a raw line that already carries the tool's name.
        self.assertIn("image ", versions)
        self.assertIn("harness-installed", versions)
        self.assertIn("row.version_number", versions)
        self.assertNotIn('"v" (version)', versions)
        self.assertIn('"Update available"', versions)
        self.assertIn('"Up to date"', versions)
        self.assertIn('"No image version to compare against"', versions)
        # Drawn only where an update really is available: a button for an npm driver, the host's
        # sentence for an image-baked one, and nothing at all for a row in step.
        self.assertIn("row.update_available == Some(true)", versions)
        self.assertIn("row.updatable", versions)
        self.assertIn("data-harness-update", versions)
        self.assertIn("row.note", versions)
        self.assertNotIn("not_updatable_sentence", versions)
        # A row the board did not describe draws one sentence and no number.
        self.assertIn("did not report a version for this harness", versions)

    def test_the_script_names_all_three_routes_and_polls_every_two_seconds(self) -> None:
        script = block(ASSETS, "The harness version board on the harness-login page.", '\\n"#;')
        self.assertTrue(script)
        self.assertIn('return "/app/harness"', script)
        self.assertIn('"/update"', script)
        self.assertIn("return updateURL(driver) + \"/\" + encodeURIComponent(job)", script)
        self.assertIn("POLL_MS = 2000", script)
        # Stops on done, on failure, on its deadline and on leaving the page.
        self.assertIn('next.state === "done"', script)
        self.assertIn('next.state === "failed"', script)
        self.assertIn("DEADLINE_MS", script)
        self.assertIn('addEventListener("beforeunload", stopPolls)', script)
        # A refusal is the host's sentence in `detail`, printed as it was written.
        self.assertIn("body.detail", script)
        self.assertIn("error.message", script)

    def test_the_update_route_takes_no_credential(self) -> None:
        start = block(HARNESS_UPDATE, "pub(super) async fn start(", "pub(super) async fn job(")
        self.assertTrue(start)
        self.assertIn("csrf_ok(&session, &form)", start)
        self.assertIn("update::start(&driver)", start)
        for banned in ("credential", "auth.json", "api_key", "DEEPSEEK_API_KEY", "sk-"):
            self.assertNotIn(banned, start, banned)
        # The JSON route refuses a stale form with a sentence, never a bare code.
        self.assertIn("did not carry the page's session token", start)


if __name__ == "__main__":
    unittest.main()
