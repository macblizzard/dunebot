"""Auth-only: the account is the one way in, and a device paired before the change still works.

`docs/APPS.md`, `docs/ACCOUNTS.md` and `docs/CONTAINER.md` state the design; the Rust tests in
`duned/src/routes.rs`, `duned/src/web/tests.rs` and `duned/tests/` prove the behaviour. Swift does not
build on this host, so these are source guards for the two properties a diff can quietly undo:

* **No pairing UI exists in either app.** No code field, no QR, no invite, no `dunebot://pair`, no
  "pair a host" empty state. The only host entry is Sign in.
* **The host says no consistently.** `pair/*` answers `410 Gone` with the one sentence, `duned pair`
  refuses with it, the web app has no pairing page, and the legacy refresh-token exchange is kept and
  marked as such.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
APPS = ROOT / "Apps"
SOURCES = ROOT / "Sources"
DAEMON = ROOT / "duned" / "src"
TESTS = ROOT / "duned" / "tests"
DOCS = ROOT / "docs"

MAIN = (DAEMON / "main.rs").read_text(encoding="utf-8")
ROUTES = (DAEMON / "routes.rs").read_text(encoding="utf-8")
PAIRING = (DAEMON / "pairing.rs").read_text(encoding="utf-8")
CLI = (DAEMON / "cli.rs").read_text(encoding="utf-8")
WEB = (DAEMON / "web" / "mod.rs").read_text(encoding="utf-8")
WEB_TESTS = (DAEMON / "web" / "tests.rs").read_text(encoding="utf-8")
CLI_TESTS = (TESTS / "cli.rs").read_text(encoding="utf-8")

#: The sentence every retired surface answers with.
REMOVED = "Pairing was removed. Create an account with `duned user add <name>` and sign in with its username and password."

#: Names that must not exist anywhere in the apps: each is a pairing surface or its plumbing.
GONE_SYMBOLS = (
    "PairHostSheet",
    "PairingSheet",
    "PairAnotherDeviceSheet",
    "ConnectServerSheet",
    "ConnectServerScreen",
    "MacPairAnotherSheet",
    "PairingLink",
    "PairClaimBody",
    "ServerConnectModel",
    "ServerDiscovery",
    "QRCodeView",
    "QRScannerView",
    "PairingPayload",
    "dunebot://pair",
)

#: User-visible copy that only a pairing UI would carry.
GONE_COPY = (
    "Pair a host",
    "Pair host",
    "Pair this Mac",
    "Pair this phone",
    "Pair another device",
    "Pairing code",
    "Re-pair",
    "Sign in with an account instead",
    "Pair with a code instead",
)


def swift_files() -> list[pathlib.Path]:
    return sorted(list(SOURCES.rglob("*.swift")) + list(APPS.rglob("*.swift")))


def code_only(source: str) -> str:
    """The source without `//` comment lines: prose may name a retired surface, code may not."""
    return "\n".join(
        line for line in source.splitlines() if not line.strip().startswith("//")
    )


class NoPairingUIFileExists(unittest.TestCase):
    def test_the_pairing_screens_and_plumbing_are_deleted(self) -> None:
        for name in GONE_SYMBOLS:
            self.assertEqual(
                list(ROOT.rglob(f"{name}.swift")),
                [],
                f"{name}.swift still exists",
            )

    def test_no_swift_file_names_a_pairing_surface(self) -> None:
        offenders = []
        for path in swift_files():
            text = code_only(path.read_text(encoding="utf-8"))
            for name in GONE_SYMBOLS:
                if name in text:
                    offenders.append(f"{path.relative_to(ROOT)}: {name}")
        self.assertEqual(offenders, [], "pairing plumbing survived:\n  " + "\n  ".join(offenders))

    def test_no_app_shows_pairing_copy(self) -> None:
        offenders = []
        for path in swift_files():
            if not str(path.relative_to(ROOT)).startswith("Apps/"):
                continue
            text = code_only(path.read_text(encoding="utf-8"))
            for copy in GONE_COPY:
                if copy in text:
                    offenders.append(f"{path.relative_to(ROOT)}: {copy}")
        self.assertEqual(offenders, [], "pairing UI copy survived:\n  " + "\n  ".join(offenders))

    def test_each_app_has_exactly_one_way_in(self) -> None:
        mac_store = (APPS / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
        mobile_env = (APPS / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
        # One presented sheet for a host, and it is the sign-in.
        self.assertIn("isSignInSheetPresented", mac_store)
        self.assertNotIn("isPairSheetPresented", mac_store)
        self.assertIn("isSignInPresented", mobile_env)
        self.assertNotIn("isPairingPresented", mobile_env)
        # The signed-out states say Sign in, not Pair.
        for relative in ("DuneMac/Sidebar/BotSidebarView.swift", "DuneMobile/Views/BotListScreen.swift"):
            text = code_only((APPS / relative).read_text(encoding="utf-8"))
            self.assertIn("Sign in", text, relative)
            for gone in ("Pair host", "Pair a host", "Pair with your host", "Pair a device"):
                self.assertNotIn(gone, text, relative)


class TheHostAnswersGone(unittest.TestCase):
    def test_every_pair_route_mounts_the_gone_handler(self) -> None:
        for verb, route in (("post", "/v1/pair/start"), ("get", "/v1/pair/host"),
                            ("post", "/v1/pair/claim")):
            self.assertIn(f'route("{route}", {verb}(routes::pairing_removed))', MAIN, route)

    def test_the_handler_is_410_with_the_sentence(self) -> None:
        handler = ROUTES.split("pub async fn pairing_removed()", 1)[1].split("pub async fn token(", 1)[0]
        self.assertIn("StatusCode::GONE", handler)
        self.assertIn("crate::pairing::REMOVED", handler)
        self.assertIn(REMOVED, PAIRING)

    def test_duned_pair_refuses_with_the_same_sentence(self) -> None:
        run = CLI.split("pub async fn run_pair(", 1)[1].split("#[derive(Clone, Copy, PartialEq, Eq)]", 1)[0]
        self.assertIn("crate::pairing::REMOVED", run)
        self.assertIn("1\n}", run, "a refusal must exit non-zero")
        self.assertNotIn("pair/start", run, "it must not dial the retired route")
        self.assertIn("Pairing was removed", CLI_TESTS)
        self.assertIn("duned user add", CLI_TESTS)

    def test_the_web_app_has_no_pairing_page(self) -> None:
        form = WEB.split("fn login_form(", 1)[1].split("async fn login_page", 1)[0]
        for gone in ('name="code"', 'name="device"', 'name="refresh"', "Pairing code", "duned pair"):
            self.assertNotIn(gone, form, gone)
        self.assertIn("duned user add", form, "the page names the first-user command")
        # There is no claim/verify path left, and the old code link is only a sentence.
        self.assertNotIn("fn claim(", WEB)
        self.assertNotIn("fn verify_device(", WEB)
        self.assertNotIn("pairing.redeem", WEB)
        self.assertIn("crate::pairing::REMOVED", WEB)
        self.assertIn("a_retired_code_link_lands_on_the_sign_in_page_with_the_sentence", WEB_TESTS)
        self.assertIn("a_retired_pairing_code_cannot_sign_in", WEB_TESTS)


class TheLegacyDevicePathIsKept(unittest.TestCase):
    def test_token_still_exchanges_a_pre_removal_refresh_token(self) -> None:
        token = ROUTES.split("pub async fn token(", 1)[1].split("pub async fn devices(", 1)[0]
        self.assertIn("**LEGACY: the pre-account device pair.**", token)
        self.assertIn("verify_refresh(&body.device_id, &presented)", token)
        # And the Rust test that runs it, not just the source shape.
        self.assertIn("a_device_paired_before_the_removal_can_still_mint_a_token", ROUTES)

    def test_minting_a_new_pair_is_impossible(self) -> None:
        # Nothing calls `pairing.mint()` or `pairing.redeem()` outside the retired store itself.
        for path in (DAEMON.rglob("*.rs")):
            if path.name == "pairing.rs":
                continue
            text = path.read_text(encoding="utf-8")
            self.assertNotIn(".pairing.mint(", text, path.name)
            self.assertNotIn(".pairing.redeem(", text, path.name)


class LocalComputerRegistersFromAnAccount(unittest.TestCase):
    def test_the_bearer_comes_from_the_record_s_not_a_device_pair(self) -> None:
        service = (APPS / "DuneMac" / "LocalComputer" / "LocalComputerService.swift").read_text(encoding="utf-8")
        bearer = service.split("private static func bearer(for address:", 1)[1].split("/// Revoke this Mac", 1)[0]
        self.assertIn("source: try address.credentialSource()", bearer)
        self.assertNotIn("pair: .init(", bearer)

    def test_the_session_is_the_machine_in_the_device_list(self) -> None:
        # The Mac signs in with a label naming the machine, and the local-computer channel uses that
        # same session id, so the row in `/v1/account/sessions` is the one to revoke.
        store = (APPS / "DuneMac" / "Workspace" / "WorkspaceStore.swift").read_text(encoding="utf-8")
        sign_in = store.split("func signIn(host rawHost: String", 1)[1].split("/// Store the record", 1)[0]
        self.assertIn('label: "Mac · \\(ProcessInfo.processInfo.hostName)"', sign_in)
        service = (APPS / "DuneMac" / "LocalComputer" / "LocalComputerService.swift").read_text(encoding="utf-8")
        self.assertIn("address.deviceID", service, "the local computer is keyed by the session id")


class TheDocsSayOneWayIn(unittest.TestCase):
    def test_apps_doc(self) -> None:
        apps = (DOCS / "APPS.md").read_text(encoding="utf-8")
        self.assertIn("## One way in: sign in", apps)
        section = apps.split("## One way in: sign in", 1)[1].split("\n## ", 1)[0]
        self.assertIn("/v1/account/login", section)
        self.assertIn("duned user add", section)
        self.assertIn("410", section)

    def test_accounts_threat_model(self) -> None:
        accounts = (DOCS / "ACCOUNTS.md").read_text(encoding="utf-8")
        self.assertIn("one way in", accounts)
        self.assertIn("On a LAN-only host, the password is the perimeter", accounts)

    def test_container_docs(self) -> None:
        container = (DOCS / "CONTAINER.md").read_text(encoding="utf-8")
        self.assertIn("duned user add", container)
        self.assertIn("410", container)
        docker = (ROOT / "deploy" / "docker" / "README.md").read_text(encoding="utf-8")
        self.assertIn("duned user add", docker)
        self.assertNotIn("docker compose exec duned duned pair", docker)


if __name__ == "__main__":
    unittest.main()
