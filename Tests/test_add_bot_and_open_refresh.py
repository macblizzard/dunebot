"""Add bot works on a host with no engine, and the open conversation repaints when a reply lands.

Two owner reports against 0.1.708 on a containerised host that has no engine:

1. **Add bot was refused with "not connected".** The sheet's Create went to `AppModel.addBot`, which
   called `client.createProfile` — the engine's `profiles.create`, over the relay socket. A host with
   no engine never dials that socket (`GatewayClientActor.perform` throws `GatewayError.notConnected`
   at `guard transport != nil`), so the red sentence under the sheet was that error and no bot was
   ever made. The daemon has had `POST /v1/bots` the whole time.
2. **The open conversation did not repaint when a reply arrived.** The pane is fed by the live turn
   stream; every other surface (the row's preview, the unread badge, the notification) is fed by
   `GET /v1/bots`. The stream drops what nobody is subscribed to (`duned/src/harness_turn.rs`, the
   `events` route's own comment), and the one read designed to repair a missed turn —
   `reconcileOpenChatWithHost` — sat behind `transportIsUp()`, which is false on a host whose socket
   is never dialled. Leaving the bot and coming back re-read through the open path, which is why that
   was the only thing that worked.

Swift does not build on this host, so these are source-level guards on the wiring: the route, the
body, the error that reaches the sheet, the published writes a pane observes, and the refresh doors.

**Which decision is asserted, after the routing table.** This file used to pin `addBot`'s own
`enginePresence == .absent` shortcut and `BotEventsClient`'s second copy of `POST /v1/bots`. Both were
superseded by `HostRoute` (`Sources/DuneKit/HostRoute.swift`, `Tests/test_engine_routes.py`): the
table is now the one place that says where a create goes, and `GatewayClient.createBot` →
`BridgeBotSessionPointer` is the one writer of the route. The guarantees this file exists for are
unchanged and are asserted against the surviving mechanism — a host with no engine still cannot
reach the engine route, the create still posts the sheet's fields to the host's own bots route, the
host's `409`/`422` sentence still reaches the sheet, and the new bot is still on screen and open
without the reader refreshing. What they cannot prove is that `POST /v1/bots` really writes a
binding — that is the Rust suite's (`duned/tests/bot_create.rs`, `duned/src/bot_admin.rs`).
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
POINTER = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
ADMIN_VIEWS = (ROOT / "Sources" / "DuneUI" / "BotAdminViews.swift").read_text(encoding="utf-8")
MAC_SCROLL = (ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptScroll.swift").read_text(
    encoding="utf-8")
MAC_ROOT = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift").read_text(
    encoding="utf-8")
IOS_LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(
    encoding="utf-8")
IOS_SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(
    encoding="utf-8")
MAC_SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift").read_text(
    encoding="utf-8")


def flat(source: str) -> str:
    """One line of source, so a guard is about the code and not about its formatting."""
    return re.sub(r"\s+", " ", source)


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when an anchor is gone."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


ADDBOT = block(MODEL, "public func addBot(name: String, description: String, soul: String,",
               "// MARK: - One bot's SOUL")
CREATE_ON_HOST = block(MODEL, "private func createBotOnHost(", "private func firstInstalledDriver")
ADOPT = block(MODEL, "private func adoptHostBot(", "/// `POST /v1/bots/{profile}/ask`")
# The one writer of `POST /v1/bots`: the bridge pointer behind `GatewayClient.createBot`, which is
# what the routing table's `botCreate` names.
CREATE_REQUEST = block(POINTER, "public func createBot(name: String, persona: String?,",
                       "/// `PATCH /v1/bots/{profile}`")
RECONCILE = block(MODEL, "private func reconcileOpenChatWithHost(",
                  "/// One re-read of the conversation on screen")
REFRESH_OPEN = block(MODEL, "public func refreshOpenConversation(",
                     "/// Retry a dropped connection")


class AddBotPostsToTheHostRoute(unittest.TestCase):
    """`POST /v1/bots`, with the fields the sheet collected."""

    def test_the_client_has_a_create_that_posts_to_the_hosts_bots_route(self):
        self.assertTrue(CREATE_REQUEST, "the bot-create route is gone from the bridge pointer")
        self.assertIn('appendingPathComponent("bots")', CREATE_REQUEST)
        self.assertIn('request.httpMethod = "POST"', CREATE_REQUEST)
        # …and the model reaches it through the client, not a URL of its own.
        self.assertIn("try await client.createBot(", MODEL)
        self.assertNotIn("appendingPathComponent(\"bots\")", MODEL)

    def test_the_body_is_the_sheets_fields_and_the_driver_it_will_run(self):
        body = flat(CREATE_REQUEST)
        # Name, and the description as the binding's persona.
        self.assertIn('var body: [String: Any] = ["name": name]', body)
        self.assertIn('body["persona"] = persona', body)
        # The driver (`harness` is the binding's own field name) and the model it will use.
        self.assertIn('body["harness"] = driver', body)
        self.assertIn('body["model"] = model', body)

    def test_the_model_sends_the_driver_the_host_reports_installed(self):
        # The app must not invent a driver: the host's own list says which one it can execute.
        self.assertIn("chosen = await firstInstalledDriver()", flat(CREATE_ON_HOST), 
                      "an unnamed driver falls back to the host's own installed list")
        drivers = block(MODEL, "private func firstInstalledDriver", "private func adoptCreated")
        self.assertIn("providerCredentials()", drivers)
        self.assertIn("first(where: { $0.installed })", drivers)

    def test_add_bot_carries_a_harness_and_a_model(self):
        # `harness` is the binding's own field name and what the create route reads (`driver` is its
        # accepted alias); the app's own vocabulary follows it.
        self.assertIn("harness: String? = nil, model: String? = nil", flat(ADDBOT))


class AddBotDoesNotRequireASocket(unittest.TestCase):
    """The gate is whether the host answers, not whether a relay socket is open."""

    def test_the_table_decides_and_the_host_route_comes_first(self):
        body = flat(ADDBOT)
        # The one decision, and the arm that needs no socket is the first one: a host that has no
        # engine is answered by `hostPath(for: .botCreate)` itself, so there is no `enginePresence`
        # shortcut left to drift out of step with the table.
        self.assertIn("switch hostPath(for: .botCreate) { case .host: return try await createBotOnHost(", body,
                      "the engine-free host must take the host route first")
        self.assertNotIn("enginePresence == .absent", body,
                         "a second routing decision beside the table is the ad-hoc path it replaced")
        # …and the `.host` arm precedes the engine call, or it is decoration.
        self.assertLess(body.index("case .host:"), body.index("client.createProfile"))

    def test_a_dead_socket_falls_back_to_the_host_route(self):
        body = flat(ADDBOT)
        self.assertIn("guard Self.meansNoEngine(error.localizedDescription)", body)
        self.assertIn("Self.meansNotConnected(error)", body)
        self.assertIn("return try await createBotOnHost(slug, persona: trimmedDescription", body)
        # The fallback is inside the `.engine` arm — a failure of the channel, not a routing rule.
        self.assertGreater(body.rindex("return try await createBotOnHost(slug, persona: trimmedDescription"),
                           body.index("case .engine:"))
        # "not connected" is recognised as the socket's absence, not as a failed create.
        helper = block(MODEL, "static func meansNotConnected(", "/// Whether a bot is served")
        self.assertIn("gateway == .notConnected", helper)

    def test_the_sheet_has_no_connected_pre_condition(self):
        # The sheet decides a name is creatable; it never asks whether a socket is open.
        self.assertNotIn("connection.isLive", ADMIN_VIEWS)
        self.assertNotIn(".disabled(!canCreate || ", ADMIN_VIEWS)
        self.assertIn("guard first.isLetter || first.isNumber else { return false }",
                      flat(ADMIN_VIEWS))

    def test_the_engine_free_path_is_documented_where_the_sheet_is(self):
        self.assertIn("no** connected pre-condition", ADMIN_VIEWS)


class TheHostsValidationReachesTheSheet(unittest.TestCase):
    """A 409 or a 422 is the host's sentence, not a swallowed failure."""

    def test_the_client_throws_the_hosts_detail_and_status(self):
        # The create/edit route's refusal is the bot-lifecycle one: `BotEventsError.hostRefused`
        # carries the host's sentence verbatim (`duned/src/bot_admin.rs` answers `{detail, code}`),
        # so the sheet can print a duplicate name as the host wrote it.
        self.assertIn("case hostRefused(status: Int, detail: String)",
                      flat(CLIENT))
        self.assertIn("throw BotEventsError.hostRefused(status: http.statusCode,",
                      flat(CREATE_REQUEST))
        self.assertIn('detail: Self.detail(from: data) ?? ""', flat(CREATE_REQUEST))

    def test_the_hosts_sentence_is_the_error_description(self):
        message = block(CLIENT, "public var message: String {", "public var errorDescription")
        self.assertIn("case .hostRefused(let status, let detail):", message)
        self.assertIn("if !sentence.isEmpty { return sentence }", flat(message))

    def test_the_sheet_prints_the_errors_own_words_and_stays_open(self):
        create = block(ADMIN_VIEWS, "private func create() async {", "\n}")
        body = flat(create)
        self.assertIn("failure = error.localizedDescription", body)
        # No dismissal in the catch: a refused name leaves the sheet, and the name, where they are.
        catch = body.split("} catch {", 1)[1]
        self.assertNotIn("dismiss()", catch.split("}", 1)[0])

    def test_failure_is_drawn_in_the_sheet(self):
        self.assertIn("if let failure {", ADMIN_VIEWS)
        self.assertIn("Text(failure)", ADMIN_VIEWS)


class ANewBotAppearsWithoutARefresh(unittest.TestCase):
    """The create's own answer paints the row; nothing waits for a re-list or a reader's pull."""

    def test_the_answer_is_adopted_into_the_published_list_and_route(self):
        body = flat(ADOPT)
        self.assertIn("turnRoutes[id] = .harness", body)
        self.assertIn("await botEvents?.rememberRoute(.harness, for: id)", body)
        # The row is the host's own roster row for the bot it just wrote — one read in the same turn
        # the sheet closes, so the list draws what the host stored, not a copy of the sheet's fields.
        self.assertIn("await loadBots()", body)
        self.assertNotIn("harnessRoster.append(", body, "the roster read is the row, not a guess")
        # …and it opens, so the first prompt has a conversation to go into and a subscribed stream.
        self.assertIn("await selectBot(id)", body)
        self.assertIn("await openNow(id)", body)

    def test_add_bot_returns_the_id_the_host_made(self):
        body = flat(CREATE_ON_HOST)
        self.assertIn("let created = try await client.createBot(", body)
        self.assertIn("await adoptHostBot(id: created)", body)
        self.assertIn("return created", body)

    def test_the_pane_holds_no_private_copy_of_the_list(self):
        # Both shells draw `model.bots`, which is `@Published`, so the adopted row is on screen on the
        # next body pass — a list held in `@State` could not be.
        self.assertIn("@Published public private(set) var bots: [Bot] = []", MODEL)
        self.assertIn("bots: model.bots", MAC_SIDEBAR)
        self.assertIn("bots: model.bots", IOS_LIST)


class ADeltaMutatesTheModelThePaneObserves(unittest.TestCase):
    """A streamed delta is a publish on the model the transcript draws from."""

    def test_the_delta_branch_writes_the_published_stream_text(self):
        delta = block(MODEL, "case .messageDelta(let session, let text):", "case .thinkingDelta")
        self.assertIn("appendStreamed(text)", flat(delta))
        append = block(MODEL, "private func appendStreamed(_ text: String) {", "private func setStreamed")
        body = flat(append)
        self.assertIn("streamedText += text", body)
        self.assertIn("self.streamingText = self.streamedText", body)
        self.assertIn("@Published public private(set) var streamingText: String = \"\"", MODEL)

    def test_the_writes_happen_on_the_models_own_actor(self):
        # `AppModel` is `@MainActor`, so `@Published` writes are the main actor's by construction —
        # the class of the bug that is "the update happened off the actor the view reads".
        self.assertIn("@MainActor public final class AppModel: ObservableObject", flat(MODEL))
        self.assertIn("await self.apply(event, from: .harness)", flat(MODEL))

    def test_both_panes_read_the_streaming_text_from_the_observed_model(self):
        self.assertIn("@ObservedObject var model: AppModel", MAC_SCROLL)
        self.assertIn("StreamingAssistantBubble(text: model.visibleStreamingText", flat(MAC_SCROLL))
        self.assertIn("@ObservedObject var model: AppModel", IOS_SCREEN)
        self.assertIn("MobileStreamingBubble(text: model.visibleStreamingText", flat(IOS_SCREEN))


class TurnEndReplacesTheStreamingRow(unittest.TestCase):
    """The final text lands as a row and the live bubble goes, in one published pass."""

    def test_the_completion_appends_the_row_then_clears_the_bubble(self):
        complete = block(MODEL, "case .messageComplete(let session, let text):", "case .contextUsage")
        body = flat(complete)
        appended = body.index("appendAssistantRow(id: UUID().uuidString, text: finalText")
        cleared = body.index("setStreamed(\"\")")
        stopped = body.index("isStreaming = false")
        self.assertLess(appended, cleared, "the row must exist before the bubble is cleared")
        self.assertLess(cleared, stopped + 1, "the bubble goes with the row, in one pass")
        self.assertIn("let finalText = text.isEmpty ? streamedText : text", body)

    def test_a_re_read_does_not_print_the_completion_again(self):
        # The completion's row carries a local id; the host's page carries its own. Matching by text
        # before keeping the local row is what stops a turn-end re-read printing the reply twice.
        refresh = block(MODEL, "private func refreshHarnessTranscript(", "/// Finish the turn")
        body = flat(refresh)
        self.assertIn("let said = Set(rows.filter { $0.role == .assistant }", body)
        self.assertIn("return !said.contains(entry.text", body)

    def test_the_live_bubble_is_drawn_only_while_the_turn_runs(self):
        self.assertIn("if model.isStreaming {", MAC_SCROLL)
        self.assertIn("StreamingAssistantBubble(text: model.visibleStreamingText", flat(MAC_SCROLL))


class ForegroundRefreshIsBounded(unittest.TestCase):
    """One read at a turn end, one on foreground — never a poll."""

    def test_the_door_coalesces(self):
        body = flat(REFRESH_OPEN)
        self.assertIn("guard !openRefreshInFlight else { return }", body)
        self.assertIn("openRefreshInFlight = true", body)
        self.assertIn("defer { openRefreshInFlight = false }", body)
        self.assertIn('await reconcileOpenChatWithHost(reason)', body)

    def test_a_harness_conversation_is_read_over_http_not_behind_the_socket(self):
        body = flat(RECONCILE)
        self.assertIn("if !harnessOwns(bot) { guard await transportIsUp() else { return } }", body,
                      "the relay may not gate a conversation the daemon serves over HTTP")
        # The stamp check is still what decides *whether* to read at all.
        self.assertIn("latestHostStamp(for: bot) > (transcriptHostStamp[bot] ?? .distantPast)", body)

    def test_there_are_exactly_three_doors_and_no_clock(self):
        calls = re.findall(r"refreshOpenConversation\(", MODEL)
        # Declaration + the turn-end Task. The two shells hold the foreground door.
        self.assertEqual(len(calls), 2, "AppModel should have one call site: the turn ending")
        self.assertIn('await self?.refreshOpenConversation("the turn ended")', flat(MODEL))
        self.assertEqual(MAC_ROOT.count("refreshOpenConversation("), 1)
        self.assertEqual(IOS_LIST.count("refreshOpenConversation("), 1)
        # Nothing new re-reads on a timer: a poll is what this replaces, not what it adds.
        self.assertNotIn("Timer.scheduledTimer(withTimeInterval: 2", MODEL)

    def test_a_turn_end_read_is_deferred_past_the_reply_on_screen(self):
        complete = block(MODEL, "case .messageComplete(let session, let text):", "case .contextUsage")
        self.assertIn("Task { @MainActor [weak self] in await self?.refreshOpenConversation",
                      flat(complete))


class ARepaintDoesNotJumpTheTranscript(unittest.TestCase):
    """A re-read keeps the reading position; only a reader already at the end follows."""

    def test_the_mac_holds_the_anchor_instead_of_jumping(self):
        handler = block(MAC_SCROLL, ".onChange(of: model.transcriptReloads)", ".onChange(of: search.query)")
        body = flat(handler)
        self.assertIn("anchorHold.hold(pinnedToBottom: followsBottom", body)
        self.assertNotIn("followsBottom = true", body)
        self.assertNotIn("scrollRequest += 1", body)

    def test_the_phone_follows_only_when_it_was_already_following(self):
        handler = block(IOS_SCREEN, ".onChange(of: model.transcriptReloads) {",
                        ".onChange(of: model.transcript.count)")
        body = flat(handler)
        self.assertIn("if followsStream { settleAtBottom(proxy) }", body)
        self.assertNotIn("followsStream = true", body)


class TheEngineOnlyVerbsAreNotOffered(unittest.TestCase):
    """An offered control that can only refuse is the defect, not the message."""

    def test_the_active_switch_is_hidden_on_an_engine_free_host(self):
        self.assertIn("private let engineBacked: Bool", ADMIN_VIEWS)
        self.assertIn("if engineBacked {", ADMIN_VIEWS)
        self.assertIn("engineBacked: model.enginePresence != .absent", MAC_SIDEBAR)
        self.assertIn("engineBacked: model.enginePresence != .absent", IOS_LIST)

    def test_a_harness_bot_is_deleted_by_the_hosts_route(self):
        delete = block(MODEL, "public func deleteBot(_ profile: String) async throws {", "/// Turn a bot off")
        body = flat(delete)
        self.assertIn("if harnessOwns(profile), let events = botEvents {", body)
        self.assertIn("try await events.deleteHostBot(profile)", body)
        self.assertIn("} else { try await client.deleteBot(profile) }", body)

    def test_a_harness_bots_description_is_a_patch_to_its_persona(self):
        configure = block(MODEL, "public func configureDescription(botID: String",
                          "// MARK: Managing bots")
        body = flat(configure)
        # The route, not the socket: `botEdit` is `.host` for a bot the daemon owns, and a persona is
        # the binding's field — so the PATCH is the table's path and `profiles.configure` is not.
        self.assertIn("if case .host = path(for: .botEdit, bot: botID) {", body)
        self.assertIn("try await client.editBot(botID, persona: text, model: nil, driver: nil)", body)
        self.assertIn("try await client.configureDescription(profile: botID, description: text)", body)


if __name__ == "__main__":
    unittest.main()
