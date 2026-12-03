"""Computer use, vault cards and the bot-instruction install, on a host with no engine.

Three owner reports on 0.1.711 against a containerised `duned`:

* **Settings → Computer** said *the host refused the sign-in (422)* while the Mac reconnected, with
  the computer listed on the host — the socket ticket at `POST /v1/token` was refused before the
  handler saw the bearer, because the body was read through a required device pair.
* **Settings → Vault** said *could not send that; the card may have expired* for an answer the host
  answered `200` to, and a card that really had expired said nothing about when.
* **Settings → Agents** said *this host handed out no ticket for the install*, and the install it
  asked for wrote into the engine's shared root, which no harness bot reads.

These are the source-level guards for all three, and for the rule underneath them: none of the
paths may reach an engine RPC. The behaviour itself is pinned by Rust tests
(`duned/src/routes.rs`, `duned/src/credentials.rs`, `duned/src/skills.rs`) and by a live container.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

ROUTES_RS = ROOT / "duned/src/routes.rs"
CARDS_RS = ROOT / "duned/src/credentials.rs"
AUDIT_RS = ROOT / "duned/src/audit.rs"
SKILLS_RS = ROOT / "duned/src/skills.rs"
BOT_ADMIN_RS = ROOT / "duned/src/bot_admin.rs"
LOCAL_RS = ROOT / "duned/src/local_computers.rs"
MAIN_RS = ROOT / "duned/src/main.rs"
WEB_RS = ROOT / "duned/src/web/mod.rs"
SERVICE = ROOT / "Apps/DuneMac/LocalComputer/LocalComputerService.swift"
ADDRESS = ROOT / "Apps/DuneMac/Pairing/PairingAddress.swift"
TOKEN_EXCHANGE = ROOT / "Apps/DuneMac/Pairing/BridgeTokenExchange.swift"
ACCOUNT = ROOT / "Sources/DuneKit/AccountSession.swift"
CREDENTIAL = ROOT / "Sources/DuneKit/HostCredential.swift"
CARD_MODEL = ROOT / "Sources/DuneKit/CredentialCards.swift"
MAC_CARDS = ROOT / "Apps/DuneMac/Credentials/CredentialCards.swift"
MOBILE_CARDS = ROOT / "Apps/DuneMobile/Views/MobileCredentialCard.swift"
SETTINGS_VIEW = ROOT / "Apps/DuneMac/Views/LocalComputerSettingsView.swift"
VAULT_PANE = ROOT / "Apps/DuneMac/Credentials/VaultPane.swift"
HOST_ROUTE = ROOT / "Sources/DuneKit/HostRoute.swift"
DOC = ROOT / "docs/LOCAL_COMPUTER.md"


def text(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text from `start` up to the next `end`, for asserting on one function."""
    at = source.index(start)
    stop = source.index(end, at + len(start))
    return source[at:stop]


class ARegisterBodyIsAPairOrABearer(unittest.TestCase):
    """A: the 422. `POST /v1/token` must read a bearer before it judges the body."""

    def test_the_body_is_not_a_required_typed_extractor(self) -> None:
        routes = text(ROUTES_RS)
        token = block(routes, "pub async fn token(", "pub async fn devices(")
        self.assertIn("body: Option<Json<Value>>", token)
        # The shape that caused the 422: `Option<Json<TokenRequest>>` made axum deserialize the
        # body before the handler ran, so `{}` was refused with `missing field device_id`.
        self.assertNotIn("Option<Json<TokenRequest>>", token)
        self.assertIn("TokenRequest::from_value(", token)

    def test_the_pair_fields_are_optional_and_read_by_hand(self) -> None:
        routes = text(ROUTES_RS)
        pair = block(routes, "pub struct TokenRequest {", "#[derive(Serialize)]")
        self.assertIn("#[serde(default)]", pair)
        self.assertIn('value.get("device_id")', pair)
        self.assertIn('value.get("refresh_token")', pair)
        # No pair in the body is "the bearer is the credential", not a refusal.
        self.assertIn("if pair.device_id.is_empty() && pair.refresh_token.is_empty() {", pair)

    def test_the_bearer_is_still_checked_first(self) -> None:
        token = block(text(ROUTES_RS), "pub async fn token(", "pub async fn devices(")
        bearer = token.index("crate::accounts::authenticate(&st.store, &t)")
        body = token.index("TokenRequest::from_value(")
        self.assertLess(bearer, body, "a session bearer never depends on the body")

    def test_the_mac_dials_the_host_route_with_a_ticket(self) -> None:
        address = text(ADDRESS)
        self.assertIn('components.path = "/v1/local-computers/ws"', address)
        self.assertIn('URLQueryItem(name: "ticket", value: ticket)', address)
        # The route exists on the host, and it consumes the ticket it was handed.
        host = text(LOCAL_RS)
        self.assertIn("/v1/local-computers/ws", text(MAIN_RS))
        self.assertIn("st.tickets.consume_ticket(ticket.trim())", host)

    def test_the_app_uses_the_addresss_own_credential_not_a_made_up_pair(self) -> None:
        service = text(SERVICE)
        self.assertIn("address.credentialSource()", service)
        self.assertNotIn("pair: .init(deviceID: address.deviceID,", service)

    def test_a_refusal_names_the_route_and_the_hosts_sentence(self) -> None:
        service = text(SERVICE)
        self.assertIn("Could not get a socket ticket from the host (POST /v1/token): ", service)
        self.assertIn("Self.dialReason(for: error)", service)
        # A framework refusal is a bare sentence, not `{"detail": …}`: the app reads both.
        for path in (ACCOUNT, CREDENTIAL, TOKEN_EXCHANGE):
            body = text(path)
            self.assertIn('!trimmed.hasPrefix("<")', body, path.name)
            self.assertIn("prefix(200)", body, path.name)


class BTheCardSaysWhatReallyHappened(unittest.TestCase):
    """B: the answer path, and the stale sentence with the real expiry."""

    def test_the_host_retires_an_expired_card(self) -> None:
        cards = text(CARDS_RS)
        answer = block(cards, "pub(crate) fn answer(", "pub async fn cancel_card(")
        self.assertIn("retire_expired(&mut cards, card_id)", answer)
        self.assertIn('card["state"] = json!("expired")', cards)
        self.assertIn("expired_sentence(", answer)
        self.assertIn("StatusCode::GONE", answer)
        # The old numberless sentence is gone from every route (the test module below names it on
        # purpose, to prove it is gone, so only the handler code is searched).
        self.assertNotIn('"that request has expired"', cards.split("#[cfg(test)]")[0])

    def test_the_sentence_carries_the_instant_and_what_it_means(self) -> None:
        cards = text(CARDS_RS)
        sentence = block(cards, "pub(crate) fn expired_sentence(", "fn retire_expired(")
        self.assertIn("that card expired at {}", sentence)
        self.assertIn("the value is unavailable", sentence)
        self.assertIn("iso8601(", sentence)

    def test_a_waiting_bot_is_told_rather_than_told_to_wait(self) -> None:
        cards = text(CARDS_RS)
        consume = block(cards, "pub async fn consume_card(", "#[cfg(test)]")
        self.assertIn('Some("expired") => return Err(bad(StatusCode::GONE, expired_sentence(card)))',
                      consume)
        one = block(cards, "pub(crate) fn one(", "#[derive(Deserialize)]")
        self.assertIn("expired_sentence(card)", one)
        # And the state change is audited, with an event the log accepts.
        self.assertIn('audit(st, "credentials.expired"', cards)
        self.assertIn('"credentials.expired"', text(AUDIT_RS))

    def test_the_value_still_never_comes_back(self) -> None:
        view = block(text(CARDS_RS), "fn view(card: &Value) -> Value {", "/// Drop cards")
        self.assertNotIn('"values"', view)
        answer = block(text(CARDS_RS), "pub(crate) fn answer(", "pub async fn cancel_card(")
        self.assertIn('card["values"] = Value::Null;', answer)
        # The reply is a state, never the answer.
        self.assertIn('Ok(json!({ "id": card_id, "state": "answered" }))', answer)

    def test_the_apps_repeat_the_hosts_reason(self) -> None:
        model = text(CARD_MODEL)
        self.assertIn("public enum CredentialCardFailure", model)
        self.assertIn("case 410:", model)
        self.assertIn("expiredSentence(card: card)", model)
        self.assertIn('"The bot has been told the value is unavailable."', model)
        # The one-sentence-for-everything version is what made the bug unreadable.
        for path in (MAC_CARDS, MOBILE_CARDS):
            sheet = text(path)
            self.assertIn("CredentialCardFailure.sentence(for: error, card: card)", sheet)
            self.assertNotIn("may have expired", sheet)

    def test_the_phone_and_the_web_use_the_same_path(self) -> None:
        # The phone answers through the same client call, and draws the countdown.
        phone = text(MOBILE_CARDS)
        self.assertIn("model.answerCredentialCard(id: card.id, values: values)", phone)
        self.assertIn("Expires in ", phone)
        # The web form submits into the same routine — one expiry check, one field filter, one
        # vault write, one audit record.
        web = text(WEB_RS)
        self.assertIn("credentials::answer(&web.app, &session.device, &id, values)", web)
        self.assertIn('"/app/cards/{id}/answer", post(card_answer)', web)
        self.assertIn("expires in ", web)


class CTheInstallReachesEveryBot(unittest.TestCase):
    """C: the install ticket, and the directory a harness child actually reads."""

    def test_the_install_targets_a_bots_harness_home(self) -> None:
        skills = text(SKILLS_RS)
        # `.claude/skills` is the fallback and opencode's root, not the rule: the target is whatever
        # the bot's own driver reads (`harness_skills_root`), which is `.omp/agent/skills` for an
        # `omp` bot.
        self.assertIn('pub const HARNESS_SKILLS_DIR: &str = ".claude/skills";', skills)
        self.assertIn("pub fn harness_skills_root(state_home: &Path, bot: &str)", skills)
        self.assertIn("pub fn bot_targets(state_home: &Path)", skills)
        self.assertIn("crate::harness::binding::bound_bots(state_home)", skills)
        # Inside `harness_skills_root`: the bot's harness home, resolved by name.
        self.assertIn("harness_home(state_home, bot)", skills)
        self.assertIn('.join(HARNESS_SKILLS_DIR)', skills)

    def test_the_boot_install_and_a_new_bot_share_one_per_bot_function(self) -> None:
        skills = text(SKILLS_RS)
        install = block(skills, "pub fn install(", "/// One line per target")
        # Boot names the bots itself and asks the same function `POST /v1/bots` asks, per bot.
        self.assertIn("crate::harness::binding::bound_bots(state_home)", install)
        loop = block(
            install,
            "for bot in crate::harness::binding::bound_bots(state_home)",
            "    eprintln!(\n        \"skills: {} targets",
        )
        self.assertIn("install_for_bot(state_home, &bot, host_os, endpoints)", loop)
        # ...instead of building a second target list that contains bot roots: that list is how
        # boot and creation could disagree about a driver's folder without either reporting it.
        self.assertNotIn("all_targets(engine_home, state_home)", install)
        self.assertNotIn("bot_targets(state_home)", install)
        # One resolver for "where a bot's skills go", one per-bot install.
        self.assertEqual(skills.count("pub fn harness_skills_root("), 1)
        self.assertEqual(skills.count("pub fn install_for_bot("), 1)
        # A binding that cannot be read is named, not swallowed: the install says which folder it
        # fell back to instead of logging a healthy `written=N` for a bot that can see none of it.
        per_bot = block(skills, "pub fn install_for_bot(", "/// Read this host's install state")
        self.assertIn("harness_skills_root_or_reason(state_home, bot)", per_bot)
        self.assertIn("no usable binding", per_bot)
        # The read-only status keeps the combined view, so its count is the set boot writes.
        inspect = block(skills, "pub fn inspect(", "#[cfg(test)]")
        self.assertIn("all_targets(engine_home, state_home)", inspect)

    def test_the_boot_guard_covers_every_driver_and_a_missing_skill(self) -> None:
        skills = text(SKILLS_RS)
        guard = skills[skills.index("fn a_boot_reaches_a_bot_of_every_driver"):]
        for harness in ('"opencode"', '"omp"', '"dsh"', '"codex"'):
            self.assertIn(harness, guard, f"the boot guard does not cover {harness}")
        # The skill that was missing on the host, and the repair path for removing one by hand.
        self.assertIn('"file-share"', guard)
        self.assertIn("remove_dir_all(state.join(\"bots/aria/harness/.claude/skills/file-share\"))", guard)


    def test_a_new_bot_gets_its_copy_at_creation(self) -> None:
        admin = text(BOT_ADMIN_RS)
        create = block(admin, "pub fn create(", "fn discard(")
        self.assertIn("crate::skills::install_for_bot(", create)
        self.assertIn("&name,", create)

    def test_the_routes_answer_what_they_wrote(self) -> None:
        local = text(LOCAL_RS)
        answer = block(local, "fn install_answer(", "pub async fn skill_install(")
        self.assertIn('"installed_for": report.installed_for()', answer)
        self.assertIn('"bots": report.bots()', answer)
        self.assertIn('"targets"', answer)
        self.assertIn("install_answer(&report, &failed)", local)
        # The read-only status reports the same count, so the row can say it before a press.
        self.assertIn('"installed_for": self.targets.iter()', text(SKILLS_RS))
        self.assertIn('"bots": self.targets.iter()', text(SKILLS_RS))

    def test_the_row_says_installed_for_n_bots(self) -> None:
        view = text(SETTINGS_VIEW)
        self.assertIn('"Installed for \\(skill.installedFor)', view)
        self.assertIn('skill.installedFor == 1 ? "bot" : "bots"', view)
        service = text(SERVICE)
        self.assertIn('installedFor: object["installed_for"] as? Int ?? 0', service)

    def test_the_install_route_is_a_real_route_and_not_a_ticket(self) -> None:
        main = text(MAIN_RS)
        self.assertIn('"/v1/local-computers/skill"', main)
        self.assertIn(".post(local_computers::skill_install)", main)
        # The app names the route it is asking, instead of "no ticket for the install".
        service = text(SERVICE)
        self.assertIn('route: "POST /v1/local-computers/skill"', service)
        self.assertIn("Could not reach \\(route): \\(error.localizedDescription)", service)
        # The old sentence is gone from the code that runs (comments may still explain the bug).
        code = "\n".join(line for line in service.splitlines()
                          if not line.lstrip().startswith("//"))
        self.assertNotIn("handed out no ticket", code)


class NoEngineRPCOnAnyOfThem(unittest.TestCase):
    """The routing table's rule, applied to these three paths: nothing here dials an engine."""

    PATHS = (SERVICE, ADDRESS, TOKEN_EXCHANGE, ACCOUNT, CREDENTIAL, CARD_MODEL,
             MAC_CARDS, MOBILE_CARDS, SETTINGS_VIEW, VAULT_PANE,
             ROUTES_RS, CARDS_RS, SKILLS_RS, LOCAL_RS, WEB_RS)

    def test_none_of_them_performs_a_wire_method(self) -> None:
        for path in self.PATHS:
            body = text(path)
            self.assertNotIn('perform("', body, path.name)
            self.assertNotIn("client.capabilities", body, path.name)
            self.assertNotIn("profiles.configure", body, path.name)

    def test_the_host_routes_they_call_are_the_hosts_own(self) -> None:
        self.assertIn('route("/v1/token", post(routes::token))', text(MAIN_RS))
        self.assertIn('"/v1/local-computers/ws", get(local_computers::channel)', text(MAIN_RS))
        self.assertIn('"/v1/credentials/cards/{card_id}/answer", post(credentials::answer_card)',
                      text(MAIN_RS))

    def test_the_routing_table_still_declares_everything_these_paths_use(self) -> None:
        table = text(HOST_ROUTE)
        # A card is the `answer` capability's HTTP route; nothing new was invented for it.
        self.assertIn("case .answer: return \"POST /v1/bots/{bot}/messages/{turn}/answer\"", table)
        # And no capability was added to paper over these paths: the engine-method inventory is
        # unchanged by this branch.
        self.assertNotIn("localComputer", table)
        self.assertNotIn("credentialCard", table)


class TheDocumentedContract(unittest.TestCase):
    def test_the_doc_says_how_registration_cards_and_the_install_work(self) -> None:
        doc = text(DOC)
        for heading in ("How a Mac registers", "What a credential card is",
                        "What the bot-instruction install writes"):
            self.assertIn(heading, doc)
        self.assertIn("/v1/local-computers/ws?ticket=", doc)
        self.assertIn(".claude/skills", doc)
        self.assertIn("installed_for", doc)
        # The route the 422 came from, with the body a bearer-authenticated call sends.
        self.assertIn("POST /v1/token", doc)
        self.assertIn("`{}`", doc)

    def test_the_apps_page_points_at_it(self) -> None:
        apps = text(ROOT / "docs/APPS.md")
        self.assertIn("## Computer use on your own Mac", apps)
        self.assertIn("docs/LOCAL_COMPUTER.md", apps)


if __name__ == "__main__":
    unittest.main()
