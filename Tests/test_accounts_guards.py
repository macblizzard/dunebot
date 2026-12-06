"""Accounts: the four sentences a refactor would quietly break.

`docs/ACCOUNTS.md` states the design, `duned/src/accounts.rs` implements it, and the Rust unit tests
in that module prove what it does when it runs. This file pins the properties that are about *what
the code must never do* — properties no unit test can catch, because the failure is an absence:

* **No plaintext password is ever logged.** Not at boot, not on a failed sign-in, not in the CLI.
  A password in a log file is a password that has been copied somewhere you cannot revoke.
* **No default user is created.** No `admin`, no generated password printed at first boot, no
  account that exists before a person makes one.
* **Sign-in is not distinguishable by response.** Wrong user and wrong password must take one path to
  one answer; a different sentence, status or field tells an attacker which half to keep guessing.
* **A paired device appears in the device list.** Pairing and passwords mint the same session row, so
  "revoke that device" works for a device that never saw a password.

These are source-level guards in the same spirit as `test_secure_entry_card.py`: this box has no way
to stand up the distroless image with a TLS proxy in front of it, so what can be checked cheaply is
the shape of the code. The Rust tests cover the behaviour.
"""

from __future__ import annotations

import pathlib
import re
import unittest

from _daemon import DAEMON, ROOT

DUNED = DAEMON / "src"
ACCOUNTS = (DUNED / "accounts.rs").read_text(encoding="utf-8")
ROUTES = (DUNED / "routes.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")
CLI = (DUNED / "cli.rs").read_text(encoding="utf-8")
STORE = (DUNED / "store.rs").read_text(encoding="utf-8")
WEB = (DUNED / "web" / "mod.rs").read_text(encoding="utf-8")
MANIFEST = (DAEMON / "Cargo.toml").read_text(encoding="utf-8")
DOC = (ROOT / "docs" / "ACCOUNTS.md").read_text(encoding="utf-8")

#: Every file that touches a password, a hash or a session token.
SECRET_HANDLING = {
    "accounts.rs": ACCOUNTS,
    "routes.rs": ROUTES,
    "main.rs": MAIN,
    "cli.rs": CLI,
    "store.rs": STORE,
    "web/mod.rs": WEB,
}

#: `println!` / `eprintln!` / `write!` — anything that reaches a stdout, stderr or a log line.
PRINT_CALL = re.compile(r"\b(e?print(?:ln)?|write(?:ln)?)!\s*\(")


def print_calls(source: str) -> list[str]:
    """Every `println!`-family statement, joined across continuation lines, without comments."""
    lines = source.splitlines()
    out: list[str] = []
    for index, line in enumerate(lines):
        stripped = line.strip()
        if stripped.startswith("//"):
            continue
        if not PRINT_CALL.search(line):
            continue
        # A statement may continue for a few lines; take until the parentheses balance or 12 lines.
        chunk = [line]
        depth = line.count("(") - line.count(")")
        cursor = index
        while depth > 0 and cursor + 1 < len(lines) and len(chunk) < 12:
            cursor += 1
            nxt = lines[cursor]
            if nxt.strip().startswith("//"):
                continue
            chunk.append(nxt)
            depth += nxt.count("(") - nxt.count(")")
        out.append("\n".join(chunk))
    return out


class NoPasswordEverReachesALog(unittest.TestCase):
    """A log line is a copy of the secret with no owner and no expiry."""

    def test_no_print_call_interpolates_a_password(self) -> None:
        offenders: list[str] = []
        for name, source in SECRET_HANDLING.items():
            for call in print_calls(source):
                # The prompt is the one legitimate mention: it prints the *label*, never a value.
                if "Password for {name}" in call:
                    continue
                if re.search(r"\{\s*:?[^}]*\bpassword\b", call, re.IGNORECASE) or re.search(
                    r"\bpassword\)", call
                ):
                    offenders.append(f"{name}: {call.splitlines()[0].strip()}")
        self.assertEqual(
            offenders,
            [],
            "these log statements format a password into their output:\n  " + "\n  ".join(offenders),
        )

    def test_the_cli_prints_only_the_name(self) -> None:
        # The one thing `duned user` reports is what it did and to whom. Assert the success line
        # names the user and nothing else can carry the secret.
        add = ACCOUNTS[ACCOUNTS.index("crate::cli::UserCommand::Add") :
                      ACCOUNTS.index("crate::cli::UserCommand::Reset")]
        self.assertIn('println!("created user {name:?}")', add)
        self.assertNotIn("password}", add)

    def test_no_password_reaches_the_audit_stream(self) -> None:
        # `audit.rs` is a bounded JSON-lines file with a closed field set. Accounts must not write to
        # it at all: a username there would be a sign-in log, and a body there could be a password.
        self.assertNotIn("audit", ACCOUNTS, "accounts.rs must not write to the audit stream")

    def test_the_password_is_never_an_argument(self) -> None:
        # No `--password` flag exists, on `user` or anywhere else: an argument is in `ps` and in the
        # shell's history file before the process has even read it.
        self.assertNotIn("--password", CLI)
        self.assertNotIn("password_flag", CLI)
        self.assertIn("fn read_secret(", ACCOUNTS)
        # The reader is echo-off on a terminal and a plain line on a pipe — and nothing else.
        self.assertIn("libc::ECHO", ACCOUNTS)
        self.assertIn("std::io::stdin().lock().read_line", ACCOUNTS)


class NoDefaultUserIsEverCreated(unittest.TestCase):
    """Nothing exists until a person makes it."""

    def test_the_only_insert_is_the_create_path(self) -> None:
        # One INSERT INTO users, in `create_user`, called by `duned user add` and by the permitted
        # first-run branch — never by boot.
        self.assertEqual(
            len(re.findall(r"INSERT INTO users", STORE)),
            1,
            "there must be exactly one statement that creates a user",
        )
        self.assertNotIn("INSERT INTO users", MAIN)
        self.assertNotIn("INSERT INTO users", ROUTES)

    def test_boot_creates_no_account_and_prints_no_password(self) -> None:
        # The first-run behaviour is one line naming the command to run.
        boot = MAIN[MAIN.index("if store.count_users() == 0") : MAIN.index("if store.count_users() == 0") + 500]
        self.assertIn("duned user add", boot)
        self.assertNotIn("create_user", boot)
        self.assertNotIn("hash_password", boot)
        for word in ("password:", "temporary password", "generated"):
            self.assertNotIn(word, boot.lower(), f"the first-run line must not promise a {word}")

    def test_there_is_no_built_in_name(self) -> None:
        for name in ("\"admin\"", "\"administrator\"", "\"default\"", "\"root\""):
            self.assertNotIn(
                name,
                ACCOUNTS,
                f"{name} appears in accounts.rs: an account must never have a name that exists "
                "before a person chose it",
            )

    def test_creating_the_first_user_over_http_needs_a_loopback_peer(self) -> None:
        # `may_create` is the gate, and it must consult both the peer address and the proxy headers.
        for source in (ACCOUNTS, WEB):
            self.assertIn("is_loopback", source)
            self.assertIn("proxied", source)
        self.assertIn("DUNED_ACCOUNT_BOOTSTRAP", ACCOUNTS)
        self.assertIn("may_create", ACCOUNTS)


class LoginIsNotDistinguishable(unittest.TestCase):
    """Wrong user and wrong password are one answer, one path, one cost."""

    def test_one_message_for_every_credential_failure(self) -> None:
        self.assertEqual(
            len(re.findall(r'pub const LOGIN_FAILED: &str = "', ACCOUNTS)),
            1,
            "there must be exactly one failure sentence",
        )
        # Strings only: comments may explain the property (and one does, quoting the phrase it
        # forbids), but no *string literal* may offer a second answer for a second cause.
        literals = "\n".join(
            line.split("//", 1)[0] for line in ACCOUNTS.splitlines() if not line.strip().startswith("//")
        ).lower()
        for whisper in ("no such user", "unknown user", "user not found", "wrong password", "bad password"):
            self.assertNotIn(
                whisper,
                literals,
                f"`{whisper}` suggests a second answer for a second cause",
            )

    def test_the_failure_branch_carries_no_reason(self) -> None:
        login = ACCOUNTS[ACCOUNTS.index("pub async fn login(") : ACCOUNTS.index("fn throttled(")]
        self.assertIn("LOGIN_FAILED", login)
        # The body a failure answers: from the credentials arm to the next arm, there is one error
        # constructor and it carries the constant — no field, no echo of the username, no code.
        failure = login[login.index("Err(LoginError::Credentials) =>") :]
        failure = failure[: failure.index("Err(LoginError::Throttled")]
        self.assertIn("error(StatusCode::UNAUTHORIZED, LOGIN_FAILED)", failure)
        self.assertEqual(
            failure.count("error("),
            1,
            "the credentials arm must build exactly one answer",
        )
        for field in ('"user"', '"detail"', "username", "pw_hash", "exists"):
            self.assertNotIn(field, failure, f"the failure answer carries {field}")

    def test_an_unknown_user_verifies_against_a_dummy_hash(self) -> None:
        # The constant-work claim, structurally: the same `verify_password` call takes the real hash
        # or the dummy one, chosen by the same match.
        body = ACCOUNTS[ACCOUNTS.index("let user = store.user_by_username(username)") :
                       ACCOUNTS.index("if !matched {")]
        self.assertIn("dummy_hash()", body)
        self.assertIn("verify_password(phc, password)", body)
        self.assertIn("&& stored", body, "a matched dummy must not authenticate")

    def test_the_web_page_uses_the_same_sentence_and_the_same_form(self) -> None:
        self.assertIn("crate::accounts::LOGIN_FAILED", WEB)
        # One rendering function, so a failure cannot word the page differently from a fresh GET.
        self.assertEqual(len(re.findall(r"fn login_form\(", WEB)), 1)
        self.assertIn("login_form(Some(crate::accounts::LOGIN_FAILED)", WEB)


class APairedDeviceIsInTheDeviceList(unittest.TestCase):
    """One list, both ways in."""

    def test_pairing_is_gone_but_its_legacy_session_helper_remains(self) -> None:
        # No route mints or redeems a code any more; the helper stays so a row written by an old
        # release still lists and revokes like any other session.
        self.assertNotIn("pub async fn pair_claim(", ROUTES)
        self.assertIn("pub async fn pairing_removed()", ROUTES)
        self.assertIn("pub fn record_paired_session", ACCOUNTS)
        self.assertNotIn("fn claim(", WEB)

    def test_the_list_does_not_filter_out_devices_without_a_user(self) -> None:
        listing = STORE[STORE.index("pub fn list_sessions(") : STORE.index("/// One row of `users`")]
        self.assertNotIn("user_id IS NOT NULL", listing)
        self.assertNotIn("WHERE s.user_id", listing)
        # `paired` is derived from the devices table, not from a duplicated column.
        self.assertIn("LEFT JOIN devices d", STORE)

    def test_revoking_a_device_revokes_its_session_and_the_reverse(self) -> None:
        revoke = ROUTES[ROUTES.index("pub async fn revoke(") : ROUTES.index("pub async fn delete_revoked_device(")]
        self.assertIn("revoke_session", revoke)
        account_revoke = ACCOUNTS[ACCOUNTS.index("pub async fn revoke_session(") : ACCOUNTS.index("#[cfg(test)]")]
        self.assertIn("st.store.revoke(&target.id)", account_revoke)
        self.assertIn("revoke_session", account_revoke)

    def test_a_rust_test_names_the_property(self) -> None:
        self.assertIn("fn a_paired_device_and_a_password_login_share_one_list", ACCOUNTS)


class TheDocumentIsHonest(unittest.TestCase):
    """The threats that are *not* addressed are written down, not implied."""

    def test_the_required_sections_exist(self) -> None:
        for heading in (
            "## 1. What is stored",
            "## 2. The routes",
            "## 3. Throttling and first run",
            "## 4. What an operator must do",
            "## 5. What this does *not* protect against",
            "## 6. What a compromised session can and cannot do",
        ):
            self.assertIn(heading, DOC, f"docs/ACCOUNTS.md lost its `{heading}` section")

    def test_it_states_the_gaps_by_name(self) -> None:
        for gap in ("MFA", "mailer", "TLS", "plaintext HTTP"):
            self.assertIn(gap, DOC, f"docs/ACCOUNTS.md does not mention {gap}")

    def test_it_names_the_reset_procedure_and_the_expiries(self) -> None:
        for phrase in ("duned user add", "duned user reset", "30 days", "7 days", "retry_after"):
            self.assertIn(phrase, DOC)


class TheHashIsArgon2idAtTheAgreedCost(unittest.TestCase):
    def test_the_parameters_are_the_ones_agreed(self) -> None:
        self.assertIn("pub const M_COST: u32 = 64 * 1024;", ACCOUNTS)
        self.assertIn("pub const T_COST: u32 = 3;", ACCOUNTS)
        self.assertIn("pub const P_COST: u32 = 1;", ACCOUNTS)
        self.assertIn("Algorithm::Argon2id", ACCOUNTS)
        self.assertIn("Version::V0x13", ACCOUNTS)

    def test_the_crate_is_pure_rust_and_added_for_this(self) -> None:
        self.assertIn('argon2 = "0.5"', MANIFEST)
        # The runtime image gains no interpreter: the crate's own graph is blake2/password-hash/
        # base64ct, all Rust. `docs/RUST-FIRST.md` and `test_rust_first.py` hold the image rule.
        lock = (DAEMON / "Cargo.lock").read_text(encoding="utf-8")
        for crate in ("argon2", "password-hash", "blake2", "base64ct"):
            self.assertIn(f'name = "{crate}"', lock)

    def test_only_the_hash_of_a_token_is_stored(self) -> None:
        self.assertIn("pub fn token_hash(token: &str) -> String {\n    sha256_hex(token.as_bytes())", ACCOUNTS)
        # The column is named for what it holds.
        self.assertIn("token_hash   TEXT NOT NULL UNIQUE", STORE)
        self.assertNotIn("token TEXT", STORE)


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
