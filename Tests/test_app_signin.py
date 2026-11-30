"""Two ways into a host, and one credential path: a pairing code, or a username and password.

The host has had accounts since `duned/src/accounts.rs` (`docs/ACCOUNTS.md`): `POST /v1/account/login`
answers a session whose token is a bearer for the same `/v1` routes a paired device's access token
opens. The apps only knew pairing, so the owner could not sign in from anywhere without a code.

Swift does not build on this host, so these are source guards. They pin the six things that make
this one feature rather than two:

* the sign-in screen posts to the **account login route** and nowhere invented;
* no password is ever formatted into a log line, a sentence, or a stored record;
* an account session and a device pair are **one** credential path (`HostCredential.Source`), not a
  parallel one;
* a revoked session signs the app out with a message instead of 401-ing quietly;
* signing out calls the logout route (best effort) and forgets the stored credential;
* pairing is untouched, and nothing signs in automatically on a paired host.

It also guards the two host changes that make "an account session does everything a device token
does" true rather than aspirational: `/v1/token` mints a socket ticket from a session bearer, and
`/v1/ws` accepts a live session.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
SOURCES = ROOT / "Sources"
APPS = ROOT / "Apps"
DAEMON = ROOT / "duned" / "src"

ACCOUNT = (SOURCES / "DuneKit" / "AccountSession.swift").read_text(encoding="utf-8")
CREDENTIAL = (SOURCES / "DuneKit" / "HostCredential.swift").read_text(encoding="utf-8")
KNOWN = (SOURCES / "DuneKit" / "KnownHosts.swift").read_text(encoding="utf-8")
ADDRESS = (APPS / "DuneMac" / "Pairing" / "PairingAddress.swift").read_text(encoding="utf-8")
STORE = (APPS / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
PAIRING_STORE = (APPS / "DuneMac" / "Pairing" / "PairingStore.swift").read_text(encoding="utf-8")
MAC_SHEET = (APPS / "DuneMac" / "Pairing" / "AccountSignInSheet.swift").read_text(encoding="utf-8")
MOBILE_HOST = (APPS / "DuneMobile" / "App" / "PairedHost.swift").read_text(encoding="utf-8")
MOBILE_ENV = (APPS / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
MOBILE_SHEET = (APPS / "DuneMobile" / "Views" / "AccountSignInSheet.swift").read_text(encoding="utf-8")
MOBILE_APP = (APPS / "DuneMobile" / "DuneMobileApp.swift").read_text(encoding="utf-8")
PAIRING_SHEET = (APPS / "DuneMobile" / "Views" / "PairingSheet.swift").read_text(encoding="utf-8")
MAC_PAIR_SHEET = (APPS / "DuneMac" / "Pairing" / "PairHostSheet.swift").read_text(encoding="utf-8")
ROUTES = (DAEMON / "routes.rs").read_text(encoding="utf-8")
ACCOUNTS = (DAEMON / "accounts.rs").read_text(encoding="utf-8")
DOCS = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (same helper as the other guards)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def swift_files() -> list[pathlib.Path]:
    return sorted(list(SOURCES.rglob("*.swift")) + list(APPS.rglob("*.swift")))


class TheAppPostsToTheAccountRoute(unittest.TestCase):
    """One route, spelled once: `/v1/account/login`."""

    def test_the_client_posts_to_the_host_s_login_route(self):
        self.assertIn('appendingPathComponent("v1/account/login")', ACCOUNT)
        self.assertIn('request.httpMethod = "POST"', ACCOUNT)
        # The body the daemon reads: `Accounts::login` deserialises `{username, password, label?}`.
        login = block(ACCOUNT, "private struct LoginBody: Encodable", "}")
        for field in ("username", "password", "label"):
            self.assertIn(field, login)

    def test_the_route_is_the_daemon_s(self):
        self.assertIn('route("/v1/account/login", post(accounts::login))',
                      (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8"))
        request = block(ACCOUNTS, "pub struct LoginRequest {", "}")
        for field in ("username", "password", "label"):
            self.assertIn(field, request)

    def test_both_apps_call_it(self):
        mac = block(STORE, "func signIn(host rawHost: String", "/// Store the record")
        self.assertIn("AccountSignInClient(origin: origin)", mac)
        self.assertIn(".login(username: username, password: password)", mac)
        mobile = block(MOBILE_ENV, "func signIn(host rawHost: String", "func signedOut")
        self.assertIn("AccountSignInClient(origin: base)", mobile)
        self.assertIn(".login(username: username, password: password", mobile)

    def test_the_screen_collects_a_host_a_username_and_a_password(self):
        for sheet in (MAC_SHEET, MOBILE_SHEET):
            self.assertIn("username", sheet)
            self.assertIn("SecureField", sheet)
            self.assertIn("host", sheet)
        # A remembered host list, and it is a list of hosts — not credentials.
        self.assertIn("knownHosts", MAC_SHEET)
        self.assertIn("knownHosts", MOBILE_SHEET)
        self.assertIn("public struct KnownHosts", KNOWN)
        self.assertNotIn("token", KNOWN.lower().replace("no field a token", ""),
                         "the remembered-host list must not have a place for a credential")


class NoPasswordInAnyLogCall(unittest.TestCase):
    """A password is a request body and nothing else — no log, no message, no stored record."""

    LOG_CALL = re.compile(r"(ClientLog\.note|ClientLog\.error|print\(|NSLog\(|debugPrint\(|os_log)")

    def test_no_log_line_mentions_a_password(self):
        offenders = []
        for path in swift_files():
            for number, line in enumerate(path.read_text(encoding="utf-8").splitlines(), 1):
                if "password" in line.lower() and self.LOG_CALL.search(line):
                    offenders.append(f"{path.relative_to(ROOT)}:{number}: {line.strip()}")
        self.assertEqual(offenders, [], "a password reached a log call")

    def test_the_account_client_never_logs(self):
        self.assertNotIn("ClientLog", ACCOUNT)
        self.assertNotIn("print(", ACCOUNT)
        self.assertNotIn("NSLog", ACCOUNT)
        self.assertNotIn("os_log", ACCOUNT)

    def test_the_password_is_only_the_login_body(self):
        # Two occurrences, both in `login`: the argument, and the body it is encoded into. No stored
        # property anywhere.
        self.assertEqual(ACCOUNT.count("password: String"), 2,
                         "the password is an argument and a body field, never a stored property")
        self.assertNotIn("var password", ACCOUNT)
        body = block(ACCOUNT, "private struct LoginBody: Encodable", "/// `{\"detail\"")
        self.assertIn("let password: String", body)
        # And the refusal is the host's own `detail`, never a string built from the password.
        refused = block(ACCOUNT, "case .refused(let status, let detail):", "case .unreachable")
        self.assertIn("detail", refused)
        self.assertIn("return detail", refused)
        # The word may appear in a sentence ("that username and password"); the *value* may not.
        self.assertNotIn("\\(password)", ACCOUNT)
        self.assertNotIn("\\(self.password)", ACCOUNT)

    def test_neither_screen_keeps_the_password_after_a_press(self):
        for sheet in (MAC_SHEET, MOBILE_SHEET):
            self.assertIn("password = \"\"", sheet,
                          "the field must be cleared when the call returns, success or not")
            self.assertNotIn("UserDefaults.standard", sheet)
            # A screen never writes a credential; only the store does, after the call succeeded.
            for write in ("secrets.set", "pairingStore.save", "SecItemAdd"):
                self.assertNotIn(write, sheet)


class OneCredentialPath(unittest.TestCase):
    """`HostCredential` gained the account case; nothing else grew a second credential."""

    def test_the_credential_has_exactly_two_sources(self):
        source = block(CREDENTIAL, "public enum Source: Sendable, Equatable {", "\n    /// Whether this credential can still act")
        self.assertIn("case device(Pair)", source)
        self.assertIn("case account(AccountSession)", source)

    def test_one_bearer_for_both(self):
        bearer = block(CREDENTIAL, "public func bearer() async throws -> String {", "/// The device path's")
        self.assertIn("case .account(let account):", bearer)
        self.assertIn("return account.token", bearer)
        self.assertIn("case .device:", bearer)
        self.assertIn("refresh(force: false)", bearer)

    def test_refresh_keeps_its_shape_for_both(self):
        refresh = block(CREDENTIAL, "public func refresh(force: Bool) async throws -> String {", "private func mint()")
        self.assertIn("case .account(let account):", refresh)
        self.assertIn("case .device:", refresh)
        self.assertIn("markNeedsSignIn()", refresh)
        # The one-retry rule is untouched, in `send` and `openStream`.
        for name in ("public func send(", "public func openStream("):
            body = block(CREDENTIAL, name, "private func")
            self.assertIn("statusCode == 401 || first.http.statusCode == 403", body)
            self.assertIn("refresh(force: true)", body)

    def test_no_second_credential_type_exists(self):
        for path in swift_files():
            text = path.read_text(encoding="utf-8")
            self.assertNotIn("struct AccountCredential", text, path.name)
            self.assertNotIn("actor AccountCredentials", text, path.name)
            self.assertNotIn("AccountTokenExchange", text, path.name)

    def test_both_apps_ask_for_the_source_not_for_a_pair(self):
        self.assertIn("func credential(origin: URL,\n                           source: HostCredential.Source", CREDENTIAL)
        self.assertIn("source: creds.source", MOBILE_ENV)
        self.assertIn("credentialSource", MOBILE_HOST)
        # The Mac's record hands back one HostCredential for either kind.
        credential = block(ADDRESS, "func credential(session: URLSession = .shared)", "/// The source this record")
        self.assertIn("source: .account(account)", credential)
        self.assertIn("pair: .init(deviceID: deviceID", credential)

    def test_the_socket_ticket_has_one_minter_for_both(self):
        # `/v1/token` is the only minter. A device pair posts its two strings; a session posts its
        # bearer. `HostCredential` never holds a ticket — that is the split it exists to keep.
        mint = block(ACCOUNT, "public func mintTicket(_ account: AccountSession", "// MARK: Bodies")
        self.assertIn('appendingPathComponent("v1/token")', mint)
        self.assertIn("Bearer \\(account.token)", mint)
        ticket = block(ADDRESS, "func socketTicket() async throws -> String {", "/// The credential every HTTP route")
        self.assertIn("AccountSignInClient(origin: try apiOrigin()).mintTicket(account)", ticket)
        self.assertIn("BridgeTokenExchange(origin: try apiOrigin()", ticket)
        self.assertNotIn("socketTicket", CREDENTIAL)


class ARevokedSessionSignsOut(unittest.TestCase):
    """A 401 for a session is the end of it — said once, with a sentence, and out."""

    def test_the_refusal_has_its_own_state_and_sentence(self):
        self.assertIn("case needsSignIn(String)", CREDENTIAL)
        self.assertIn("public static let reSignInMessage", CREDENTIAL)
        message = block(CREDENTIAL, "public static let reSignInMessage =",
                        "\n\n    /// The same refusal")
        self.assertIn("Sign in again", message)
        self.assertIn("password", message)

    def test_a_refused_session_fires_the_sign_out_once(self):
        mark = block(CREDENTIAL, "public func markNeedsSignIn(", "// MARK: The token")
        self.assertIn("onSignOut?(why)", mark)
        self.assertIn("guard !already else { return }", mark,
                      "six calls in flight must produce one sign-out, not six")
        # `refresh(force:)` is the 401 path and it marks, rather than retrying a dead session.
        refresh = block(CREDENTIAL, "public func refresh(force: Bool) async throws -> String {", "private func mint()")
        self.assertIn("if force {\n                markNeedsSignIn()", refresh)

    def test_the_mac_signs_out_and_shows_the_sentence(self):
        self.assertIn("wireSignOut(fresh)", STORE)
        self.assertIn("setSignOutHandler", STORE)
        self.assertIn("await self?.signOut(reason: message, notifyHost: false)", STORE)
        sign_out = block(STORE, "func signOut(reason: String? = nil", "/// Forget the sign-in notice")
        self.assertIn("signInNotice = reason", sign_out)
        self.assertIn("isSignInSheetPresented = true", sign_out)
        self.assertIn("pairing = nil", sign_out)

    def test_the_phone_signs_out_and_shows_the_sentence(self):
        self.assertIn("setSignOutHandler", MOBILE_ENV)
        signed_out = block(MOBILE_ENV, "func signedOut(_ message: String) async {", "func unpair()")
        self.assertIn("await unpair()", signed_out)
        self.assertIn("signInNotice = message", signed_out)
        self.assertIn("isSignInPresented = true", signed_out)

    def test_an_expired_session_asks_for_a_password_without_a_request(self):
        bearer = block(CREDENTIAL, "public func bearer() async throws -> String {", "/// The device path's")
        self.assertIn("isPastAbsoluteExpiry", bearer)
        self.assertIn("markNeedsSignIn(HostCredential.expiredMessage)", bearer)


class SignOutCallsLogoutAndClears(unittest.TestCase):
    """`POST /v1/account/logout`, best effort, then nothing stored."""

    def test_the_client_has_a_logout_route(self):
        logout = block(ACCOUNT, "public func logout(_ account: AccountSession", "// MARK: The device list")
        self.assertIn('appendingPathComponent("v1/account/logout")', logout)
        self.assertIn("Bearer \\(account.token)", logout)
        self.assertIn("try? await session.data(for: request)", logout,
                      "best effort: signing out must not fail on a host that is asleep")

    def test_the_mac_sign_out_calls_it_before_forgetting(self):
        sign_out = block(STORE, "func signOut(reason: String? = nil", "/// Forget the sign-in notice")
        self.assertIn(".logout(account)", sign_out)
        self.assertIn("pairingStore.clear()", sign_out)
        self.assertLess(sign_out.index(".logout(account)"), sign_out.index("pairingStore.clear()"))

    def test_the_phone_sign_out_calls_it_before_forgetting(self):
        unpair = block(MOBILE_ENV, "func unpair() async {", "/// Drop the socket but keep the pairing")
        self.assertIn(".logout(account)", unpair)
        self.assertIn("store.clear()", unpair)
        self.assertLess(unpair.index(".logout(account)"), unpair.index("store.clear()"))
        # Both credentials, one clear.
        clear = block(MOBILE_HOST, "func clear() {", "\n\n")
        self.assertIn("secrets.remove(tokenKey)", clear)
        self.assertIn("secrets.remove(accountTokenKey)", clear)

    def test_the_session_is_stored_where_a_pairing_is(self):
        # Mac: the same record, the same two places.
        self.assertIn("pairingStore.save(address)", STORE)
        self.assertIn("deleteKeychain()", PAIRING_STORE)
        self.assertIn("posixPermissions: 0o600", PAIRING_STORE)
        # Phone: Keychain, under its own key, never UserDefaults.
        save = block(MOBILE_HOST, "func save(host: PairedHost, session: AccountSession)", "func clear()")
        self.assertIn("secrets.set(data, for: accountTokenKey)", save)
        self.assertNotIn("defaults.set(session.token", save)
        self.assertNotIn("defaults.set(session", save)


class PairingIsUntouched(unittest.TestCase):
    """The code path stays the front door, and a paired host is never signed in automatically."""

    def test_the_pair_routes_are_still_there(self):
        self.assertIn('route("/v1/pair/claim", post(routes::pair_claim))',
                      (DAEMON / "main.rs").read_text(encoding="utf-8"))
        self.assertIn('pub async fn pair_claim(', ROUTES)
        self.assertIn('"refresh_token": refresh,', block(ROUTES, "pub async fn pair_claim(", "pub async fn token("))

    def test_the_pair_screens_still_pair(self):
        self.assertIn("store.pair(urlText: url, deviceID: deviceID, token: token)", MAC_PAIR_SHEET)
        self.assertIn("isPairSheetPresented = false", STORE)  # `pair` closes the sheet
        self.assertIn("func pair(code rawCode: String", MOBILE_ENV)
        self.assertIn("func pair(urlText: String", STORE)

    def test_no_sign_in_runs_on_its_own(self):
        # `init` restores what was stored; it never posts credentials.
        init = block(STORE, "init() {", "/// Preview / test entry point")
        self.assertNotIn("signIn(", init)
        mobile_init = block(MOBILE_ENV, "init(client: GatewayClientProtocol? = nil,", "// MARK: - Derived")
        self.assertNotIn(".login(", mobile_init)

    def test_a_paired_record_is_still_a_device(self):
        # The new fields are optional on the way in, so every record written before them is a device.
        decode = block(ADDRESS, "init(from decoder: Decoder) throws {", "func encode(to encoder: Encoder)")
        self.assertIn("decodeIfPresent(Kind.self, forKey: .kind) ?? .device", decode)
        self.assertIn("decodeIfPresent(AccountSession.self, forKey: .account)", decode)
        encode = block(ADDRESS, "func encode(to encoder: Encoder) throws {", "\n    }")
        self.assertIn("encode(kind, forKey: .kind)", encode)
        self.assertIn("encodeIfPresent(account, forKey: .account)", encode)


class TheHostLetsASessionDoWhatADeviceDoes(unittest.TestCase):
    """`docs/ACCOUNTS.md` §6 says a session opens the relay; these are the two places that make it so."""

    def test_token_accepts_a_session_bearer(self):
        token = block(ROUTES, "pub async fn token(", "pub async fn devices(")
        # The body is read by hand: `Option<Json<TokenRequest>>` made axum deserialize it before
        # the handler ran, so the `{}` a session-bearer call sends was a `422 missing field
        # device_id` — and a Mac minting a computer-use ticket reported exactly that. The bearer
        # is still checked first, and the pair is still read out of the body.
        self.assertIn("body: Option<Json<Value>>", token)
        self.assertIn("crate::accounts::authenticate(&st.store, &t)", token)
        self.assertIn('"ws_ticket": ticket', token)
        # The device body still works, and a refresh token is still not a bearer.
        self.assertIn("TokenRequest::from_value(", token)
        self.assertIn("verify_refresh(&body.device_id, &presented)", token)

    def test_the_socket_accepts_a_live_session(self):
        ws = block(ROUTES, "pub async fn ws_upgrade(", "fn truncate(")
        self.assertIn("match st.tickets.consume_ticket(&ticket)", ws)
        self.assertIn("crate::accounts::authenticate(&st.store, &ticket)", ws)
        self.assertIn("socket_principal_allowed(&st.store, &device)", ws)

    def test_a_session_gate_is_one_function(self):
        self.assertIn("pub fn authenticate_at(store: &Store, token: &str, at: f64) -> Option<SessionRow>", ACCOUNTS)
        self.assertIn("pub fn session_is_live(store: &Store, id: &str) -> bool", ACCOUNTS)
        # A paired session never bypasses its device row: a revoked device cannot re-enter through
        # the session written beside it.
        socket = block(ACCOUNTS, "pub fn socket_principal_allowed(", "/// Give a device that arrived")
        self.assertIn("if store.device_active(id) {", socket)
        self.assertIn("Some(session) if !session.paired", socket)
        self.assertIn("fn live(store: &Store, session: SessionRow, at: f64)", ACCOUNTS)

    def test_revoking_closes_the_socket_whatever_kind_it_is(self):
        logout = block(ACCOUNTS, "pub async fn logout(", "/// GET /v1/account/session")
        self.assertIn("st.relay_sockets.close_device(&session.id)", logout)
        revoke = block(ACCOUNTS, "pub async fn revoke_session(", "// ------")
        self.assertIn("let sockets_closed = st.relay_sockets.close_device(&target.id)", revoke)


class TheDocsSayBothWays(unittest.TestCase):
    def test_apps_doc_names_the_two_ways_in(self):
        section = block(DOCS, "## The credential: pair once, then refresh", "## ")
        self.assertIn("Sign in", section)
        self.assertIn("username", section)
        self.assertIn("password", section)
        self.assertIn("/v1/account/login", section)
        self.assertIn("pair", section.lower())

    def test_the_doc_says_what_each_stores(self):
        section = block(DOCS, "## The credential: pair once, then refresh", "## ")
        self.assertIn("Keychain", section)
        self.assertIn("0600", section)


if __name__ == "__main__":
    unittest.main()
