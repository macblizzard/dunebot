"""The description save and the steer offer: two behaviours a host answered wrongly.

Two reports, one shape. Both were the app deciding something the host should have been asked:

* **A description save answered `404`.** `AppModel.configureDescription` took the routing table's
  `botEdit` (`PATCH /v1/bots/{bot}`) and the client built a URL with `EndlessSessionPointer.encoded`,
  a helper that replaces the last **two** path segments because it exists for `…/{bot}/purge`. On a
  bot URL the last two segments are `bots/{bot}`, so the request went to `PATCH /v1/{bot}/{bot}` —
  a route no host serves — and the owner saw "the host refused the request (404)".
* **A correction was offered on a driver that cannot steer.** The composer drew **Send as
  correction** for every bot, and the host answered `501 steer_unsupported` with a paragraph about
  ACP. The driver table already knows (`Capabilities::session_steer`); it now travels to the app and
  decides which offer is drawn.

These read the source, because Swift does not build on this box.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
POINTER = ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift"
MODEL = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
PROVIDERS = ROOT / "Sources" / "DuneKit" / "ProviderCredentials.swift"
CREDENTIALS_RS = ROOT / "duned" / "src" / "harness" / "credentials.rs"
MAC_BAR = ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift"
PHONE_CHAT = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"

POINTER_SRC = POINTER.read_text(encoding="utf-8")
MODEL_SRC = MODEL.read_text(encoding="utf-8")


def function_body(source: str, signature: str) -> str:
    """The text from the **last** `signature` to the next top-level member.

    Last, because a protocol extension in the same file declares the same method to throw
    `BotAdminUnavailable()`; the implementation is the later one.
    """
    start = source.rindex(signature)
    tail = source[start + len(signature):]
    # A member ends at the next doc comment or declaration at the same indentation.
    stop = len(tail)
    for marker in ("\n    /// ", "\n    private func ", "\n    public func ", "\n    static func ",
                   "\n    @discardableResult"):
        found = tail.find(marker)
        if found != -1:
            stop = min(stop, found)
    return tail[:stop]


class TheDescriptionSaveTakesTheRouteTheHostHas(unittest.TestCase):
    def test_edit_bot_is_a_patch_of_the_bots_own_segment(self):
        body = function_body(POINTER_SRC, "public func editBot(_ profile: String, persona: String?")
        self.assertIn('request.httpMethod = "PATCH"', body)
        self.assertIn('appendingPathComponent("bots")', body)
        # The bug: `encoded` replaces the last two segments, so it built `/v1/{bot}/{bot}`.
        self.assertNotIn("Self.encoded(", body,
                         "editBot must not use the two-segment helper; that is the 404")
        self.assertIn("Self.profileTail(", body,
                      "the bot is the last segment, so the one-segment helper is the right one")

    def test_the_one_segment_helper_replaces_the_last_segment_only(self):
        body = function_body(POINTER_SRC, "private static func profileTail(")
        self.assertIn("parts[parts.count - 1] = escaped", body)
        self.assertIn("components.path = parts.joined(separator: \"/\")", body)

    def test_appmodel_configure_description_routes_through_the_table(self):
        body = function_body(MODEL_SRC, "public func configureDescription(botID: String")
        self.assertIn("path(for: .botEdit, bot: botID)", body)
        self.assertIn("client.editBot(botID, persona: text, model: nil, driver: nil)", body,
                      "a harness bot's description is its binding's persona, written by PATCH bots")
        # The engine's `profiles.configure` stays as the engine branch, and only there.
        self.assertIn("client.configureDescription(profile: botID, description: text)", body)

    def test_save_soul_uses_its_own_capability_not_the_description_route(self):
        body = function_body(MODEL_SRC, "public func saveSoul(_ text: String, for profile: BotID)")
        self.assertIn("path(for: .botSoul, bot: profile)", body)
        self.assertIn("events.putInstructions(bot: profile, name: nil, text: text)", body)


class TheRefusalNamesTheRouteAndTheBot(unittest.TestCase):
    def test_a_refusal_is_a_route_and_a_bot(self):
        body = function_body(POINTER_SRC, "static func refusal(method: String, path: String")
        self.assertIn("\\(method) \\(path)", body)
        self.assertIn("was refused (\\(status))", body)
        self.assertIn("this host has no such route for this bot", body)

    def test_edit_bot_passes_the_route_it_actually_called(self):
        body = function_body(POINTER_SRC, "public func editBot(_ profile: String, persona: String?")
        self.assertIn('Self.refusal(method: "PATCH", path: "/v1/bots/\\(profile)"', body,
                      "the refusal must name PATCH /v1/bots/{bot}, bot included")
        self.assertIn("detail: Self.detail(from: data)", body,
                      "the host's own sentence is kept when it sent one")


class TheCorrectionIsOfferedOnlyWhenTheDriverCanSteer(unittest.TestCase):
    def test_the_host_reports_the_driver_capability(self):
        rust = CREDENTIALS_RS.read_text(encoding="utf-8")
        self.assertIn("pub steer: bool,", rust)
        self.assertIn("steer: driver.capabilities.session_steer,", rust,
                      "the row's value is the driver table's own session_steer flag")

    def test_the_client_decodes_it_as_can_steer(self):
        swift = PROVIDERS.read_text(encoding="utf-8")
        self.assertIn("public let canSteer: Bool", swift)
        self.assertIn('canSteer: (row["steer"] as? Bool) ?? false', swift,
                      "an older host omits the field; absent reads as false, the safe answer")

    def test_appmodel_asks_the_host_and_holds_the_answer(self):
        self.assertIn("public func refreshSteerCapability() async", MODEL_SRC)
        self.assertIn("steerableDrivers = Set(drivers.filter { $0.canSteer }.map { $0.driver })",
                      MODEL_SRC)
        body = function_body(MODEL_SRC, "public func canSteer(_ bot: BotID?) -> Bool")
        self.assertIn("harnessRoster.first(where: { $0.id == bot })", body)
        self.assertIn("steerableDrivers.contains(row.harness)", body)

    def test_the_offer_carries_the_capability(self):
        body = function_body(MODEL_SRC, "public func offerSteer(_ text: String, turnID: String")
        self.assertIn("steerable: Bool", body)
        self.assertIn("SteerOffer(turnID: turnID, text: text, steerable: steerable)", body)
        send = function_body(MODEL_SRC, "public func send() async")
        self.assertIn("offerSteer(text, turnID: turn, steerable: canSteer(bot))", send)

    def test_the_mac_never_draws_the_correction_without_the_capability(self):
        source = MAC_BAR.read_text(encoding="utf-8")
        at = source.index('TextButton("Send as correction"')
        self.assertIn("if offer.steerable {", source[at - 400:at],
                      "Send as correction must sit inside `if offer.steerable`")
        at = source.index('TextButton("Cancel and send"')
        self.assertIn("} else {", source[at - 200:at],
                      "Cancel and send is the other branch, not an extra button")

    def test_the_phone_never_draws_the_correction_without_the_capability(self):
        source = PHONE_CHAT.read_text(encoding="utf-8")
        at = source.index('Button("Send as correction")')
        self.assertIn("if offer.steerable {", source[at - 400:at])
        at = source.index('Button("Cancel and send")')
        self.assertIn("} else {", source[at - 200:at])


class CancelAndSendExistsOnBothShells(unittest.TestCase):
    def test_the_model_cancels_the_turn_then_sends(self):
        body = function_body(MODEL_SRC, "public func confirmCancelAndSend() async")
        self.assertIn("events.cancel(bot: bot, turnID: offer.turnID)", body,
                      "the cancel is the same route the Stop button uses")
        self.assertIn("draft = offer.text", body)
        self.assertIn("await send()", body)

    def test_both_composers_call_it(self):
        for path in (MAC_BAR, PHONE_CHAT):
            source = path.read_text(encoding="utf-8")
            self.assertIn('"Cancel and send"', source, path.name)
            self.assertIn("model.confirmCancelAndSend()", source, path.name)

    def test_the_501_is_a_fallback_not_a_sentence_for_the_owner(self):
        self.assertIn("static func isSteerUnsupported(_ error: Error) -> Bool", MODEL_SRC)
        body = function_body(MODEL_SRC, "public func confirmSteer() async")
        self.assertIn("if Self.isSteerUnsupported(error) {", body)
        self.assertIn("steerable: false", body,
                      "a 501 turns the same offer into cancel-and-send instead of showing the 501")


if __name__ == "__main__":
    unittest.main()
