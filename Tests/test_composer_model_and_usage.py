"""The composer's model picker and token counter, on every surface, served by the host.

The owner's complaint: the composer never showed which model answers, nor what the conversation
has spent — the picker and the counter were both drawn, and neither had anything behind it. Both halves existed as *controls* —
`ComposerModelPill` and `ComposerSessionRow` were drawn in both composers — but the host served
nothing behind them: the catalogue was the engine's `model.options` (a `502` on a Dunebot host) and
usage was a block on a frame the daemon never sent. This file is the cross-end assertion, because
the two ends are a Swift UI and a Rust daemon and no compiler sees both:

* **the picker is on all three surfaces** — the Mac composer, the phone's, and `/app` — and every
  one of them is drawn by the same `Sources/DuneUI` row, not a second copy per app;
* **choosing a model patches the bot**, and the host's refusal is a sentence the surface shows while
  the old model stays the one on screen;
* **the counter shows the turn's usage and the session total**, from the host's own numbers, with
  no arithmetic in a view and no zero invented when the driver reported nothing;
* **the matrix rows name the new host routes**, so the inventory cannot fall behind the router.

Reads sources only: Swift does not build on every host that runs the suite.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

PILL = (ROOT / "Sources" / "DuneUI" / "ComposerModelPill.swift").read_text(encoding="utf-8")
ROW = (ROOT / "Sources" / "DuneUI" / "ComposerSessionRow.swift").read_text(encoding="utf-8")
COMPOSER = (ROOT / "Sources" / "DuneUI" / "Composer.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
MAC_BAR = (ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift").read_text(encoding="utf-8")
PHONE_SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
MAC_SHEET = (ROOT / "Apps" / "DuneMac" / "Views" / "MacModelSheet.swift").read_text(encoding="utf-8")
PHONE_SHEET = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSheet.swift").read_text(encoding="utf-8")
DECODER = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8")
POINTER = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")

WEB_MOD = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
WEB_JS = (ROOT / "duned" / "src" / "web" / "assets.rs").read_text(encoding="utf-8")
MAIN = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")
CATALOGUE = (ROOT / "duned" / "src" / "model_catalogue.rs").read_text(encoding="utf-8")
USAGE = (ROOT / "duned" / "src" / "usage.rs").read_text(encoding="utf-8")
HARNESS_TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
MATRIX = (ROOT / "docs" / "FEATURE_MATRIX.md").read_text(encoding="utf-8")
APPS_DOC = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")
HARNESS_DOC = (ROOT / "docs" / "HARNESS.md").read_text(encoding="utf-8")


def code(text: str) -> str:
    """A source without its `//` comments: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def between(text: str, start: str, end: str) -> str:
    """The slice from `start` to the next `end` — for reading one call or one member."""
    begin = text.index(start)
    return text[begin:text.index(end, begin)]


class ThePickerIsOnAllThreeSurfaces(unittest.TestCase):
    def test_both_native_composers_draw_the_row_once(self) -> None:
        for source, name in ((MAC_BAR, "the Mac's composer bar"),
                             (PHONE_SCREEN, "the phone's conversation screen")):
            self.assertEqual(source.count("sessionRow: ComposerSessionRow("), 1,
                             f"{name} must draw the session row exactly once")
            call = between(source, "sessionRow: ComposerSessionRow(", "onOpen:")
            for value in ("provider: model.modelProvider",
                          "model: model.modelLabel",
                          "used: model.contextUsed",
                          "limit: model.contextMax",
                          "session: model.sessionTokens",
                          "turn: model.turnTokens"):
                self.assertIn(value, call, name)

    def test_the_pill_is_the_current_model_and_a_door(self) -> None:
        body = between(PILL, "public var body: some View {", "private func modelName")
        self.assertIn("Button(action: onOpen)", body,
                      "the whole pill opens the picker: no second control beside it")
        self.assertIn("SessionLine.model(provider: provider, model: model)", body,
                      "the pill prints the model the host named, in one place")
        self.assertIn("Opens this bot's model picker", PILL)

    def test_the_picker_lists_the_hosts_catalogue(self) -> None:
        # Both sheets read the same model through the same call, so neither can drift into the
        # engine-only route on its own.
        for source, name in ((MAC_SHEET, "the Mac's sheet"), (PHONE_SHEET, "the phone's sheet")):
            self.assertIn("model.modelCatalog(for: bot.id)", source, name)
        # …and that call is the one that dispatches on the routing table.
        catalog = between(MODEL, "public func modelCatalog(for botID: String) async throws -> ModelCatalog {",
                         "\n    /// What this bot and its conversation have spent")
        self.assertIn("case .host:", catalog)
        self.assertIn("client.hostModelCatalogue(bot: botID)", catalog,
                      "a host bot's list is the host's route, not `model.options`")
        self.assertIn("case .engine:", catalog)

    def test_the_web_page_has_the_same_picker(self) -> None:
        # The picker is the composer's pill now: the pill names the model, its disclosure holds one
        # dense radio row per model, and `Use` posts the same `/model` route the old session line
        # did (Phase 3).
        model_form = between(WEB_MOD, "form id=\"model-form\" method=\"post\"",
                             "form id=\"composer\" method=\"post\"")
        self.assertIn("action={ \"/app/bots/\" (bot) \"/model\" }", model_form)
        # The radios and Use live on the composer row (HTML forbids nesting forms) and are
        # associated with the model form by `form=`, which posts it exactly as the old line did.
        form = between(WEB_MOD, "div class=\"composer-row\"", "@if !shelf.is_empty()")
        self.assertIn('type="radio" name="model" value=(id) form="model-form"', form)
        self.assertIn("checked[*current]", form,
                      "the page shows which model is pinned, not just a menu")
        self.assertIn('button type="submit" form="model-form" class="button small"', form)
        self.assertIn("span class=\"model-name\" { (selected_label) }", form,
                      "the pill carries the current model")
        # A form post, not a script: the page's CSP allows no inline handler.
        self.assertNotIn("onchange", form)
        self.assertNotIn("onchange", WEB_JS)
        self.assertIn(".route(\"/app/bots/{bot}/model\", post(set_model))", WEB_MOD)


class ChoosingAModelPatchesTheBot(unittest.TestCase):
    def test_the_host_route_the_apps_already_use_is_the_write(self) -> None:
        # The picker does not get a second write route: `PATCH /v1/bots/{bot}` is the pin.
        configure = between(MODEL, "public func configureModel(botID: String", "// MARK: Per-bot description")
        host = between(configure, "if case .host = path(for: .botEdit, bot: botID) {", "let change =")
        self.assertIn("client.editBot(botID, persona: nil, model: model, driver: nil)", host)
        self.assertIn("bots[index] = bots[index].withModel(model)", host,
                      "the roster row the pill reads must show the new pin immediately")

    def test_the_daemon_validates_the_name_against_the_drivers_catalogue(self) -> None:
        self.assertIn("crate::model_catalogue::check_model(home, &current.harness,", (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8"))
        self.assertIn("pub fn check_model(", CATALOGUE)
        self.assertIn("unknown_provider", CATALOGUE)
        # An authoritative catalogue refuses only an unknown provider. Acceptance runs through the
        # tenancy judge, which is what keeps OpenCode's short stub lenient while a model from another
        # driver — an `opencode-go/…` id on a `dsh` bot — is refused rather than stored.
        self.assertIn("match tenancy_of(dune_home, driver, &catalogue, model)", CATALOGUE)
        self.assertIn(
            "Tenancy::Offered | Tenancy::Unknown => return Ok(Some(model.to_string()))", CATALOGUE
        )

    def test_a_refusal_is_a_sentence_the_surface_shows_and_the_pin_survives(self) -> None:
        # Native: the sheet's `catch` writes the error text, and nothing clears the model first.
        select = between(MAC_SHEET, "private func select(_ option: ModelOption", "private func setEffort")
        self.assertIn("self.error = error.localizedDescription", select,
                      "the host's own sentence is what the sheet shows")
        self.assertNotIn("model = nil", select, "a refused change must not clear the pin")
        # Web: the same sentence, carried back to the page it came from.
        set_model = between(WEB_MOD, "async fn set_model(", "/// SSE. The log is replayed first")
        self.assertIn("crate::bot_admin::edit(&web.home, &bot, &edit)", set_model,
                      "one implementation: the page writes what the API writes")
        self.assertIn("?notice={}", set_model)
        self.assertIn("urlencoding::encode(&error.detail)", set_model)
        self.assertIn("if let Some(notice) = &query.notice", WEB_MOD,
                      "the page has to draw the sentence it was redirected with")


class TheCounterShowsTurnAndSession(unittest.TestCase):
    def test_the_daemon_puts_usage_on_the_final_frame(self) -> None:
        # A continued turn sums its attempts for the spend, and carries the newest attempt's own
        # context forward as `last_context` — so the builder starts at the merged total.
        call = HARNESS_TURN[HARNESS_TURN.index("let usage_for_turn = |session_id: &str|"):
                            HARNESS_TURN.index("match outcome {")]
        self.assertIn("st.store.record_turn_usage(", call,
                      "the row is written before the frame: the total already includes it")
        self.assertIn("st.store.usage_for_conversation(session_id)", call)
        # The shape lives in the one builder, and the call site hands it the engine's own gauge.
        self.assertRegex(call, r"usage_frame\(\s*usage,\s*&totals,\s*last_context,\s*window,",
                         "the composer's row is the engine's `usage_update`, not this turn's spend")
        frame = HARNESS_TURN[HARNESS_TURN.index("fn usage_frame("):HARNESS_TURN.index("\nfn fail(")]
        for key in ("input_tokens", "output_tokens", "total_tokens", "cost_usd",
                    "session_total_tokens", "session_turns", "context_used", "context_max"):
            self.assertIn(f'"{key}"', frame, key)
        # A driver that says nothing sends null rather than a zero.
        self.assertIn("None => Value::Null", call)
        self.assertIn('"usage": usage_frame', HARNESS_TURN)

    def test_the_app_decodes_it_and_the_row_prints_it(self) -> None:
        self.assertIn("case turnUsage(session: SessionID, input: Int, output: Int, total: Int, sessionTotal: Int)",
                      CLIENT)
        decoded = between(DECODER, "case \"message.done\":", "case \"tool.update\":")
        self.assertIn(".turnUsage(session: session", decoded)
        self.assertIn("usage[\"total_tokens\"]", decoded)
        self.assertIn("usage[\"session_total_tokens\"]", decoded)
        # The model's own state, so both apps read one number each.
        self.assertIn("@Published public private(set) var sessionTokens: Int?", MODEL)
        self.assertIn("@Published public private(set) var turnTokens: Int?", MODEL)
        handler = between(MODEL, "case .turnUsage(let session, _, _, let total, let sessionTotal):",
                          "case .toolStart(")
        self.assertIn("sessionTokens = sessionTotal", handler)
        self.assertIn("turnTokens = total > 0 ? total : nil", handler)
        # The row draws the gauge from `SessionLine` and keeps the totals for the tooltip, and
        # neither composer computes anything. (Since 2026-12-01 the visible number is `used/window`,
        # and since 0.1.718 it is that pair alone — no `· +N` tail.)
        self.assertIn("SessionLine.context(used: used, limit: limit)", ROW)
        self.assertNotIn("SessionLine.occupancy(", ROW)
        self.assertIn("SessionLine.tokens(session: session, turn: nil)", ROW)
        self.assertIn("public static func tokens(session: Int?, turn: Int?) -> String?", PILL)
        for source, name in ((MAC_BAR, "the Mac"), (PHONE_SCREEN, "the phone")):
            self.assertIn("session: model.sessionTokens", source, name)
            self.assertIn("turn: model.turnTokens", source, name)

    def test_a_measured_zero_is_drawn_and_nothing_jumps(self) -> None:
        # The formatter prints a zero the host measured (`0 Tokens`) and still nothing at all for a
        # host that has not said (`nil`) — the row, not this, supplies the pre-answer zero.
        tokens = between(PILL, "public static func tokens(session: Int?, turn: Int?) -> String?", "\n    }\n")
        self.assertIn("guard let session, session >= 0 else { return nil }", tokens,
                      "a measured zero is an answer; only `nil` (the host has not said) is not")
        self.assertIn("guard let turn, turn > 0 else { return total }", tokens)
        # One line, fixed width, tabular digits: a number landing cannot move the row.
        self.assertIn(".frame(width: Self.gaugeWidth, alignment: .trailing)", ROW)
        self.assertIn(".monospacedDigit()", ROW)
        # The previous turn's number goes when the next send starts (it is the tooltip's, not the
        # row's, but a `+150k` under a hover must not outlive its turn either).
        begin = between(MODEL, "private func beginLiveTurn() {", "\n    }")
        self.assertIn("turnTokens = nil", begin)

    def test_the_page_counter_is_server_rendered_and_moved_by_the_frame(self) -> None:
        self.assertIn("span class=\"tokens\" id=\"session-tokens\"", WEB_MOD)
        self.assertIn("usage_for_page(", WEB_MOD)
        self.assertIn("web.app.store.usage_for_conversation(", WEB_MOD,
                      "the page's number is the store's, not a second ledger")
        self.assertIn("setContext(event.usage.context_used, event.usage.context_max)", WEB_JS,
                      "the turn's own frame moves the gauge before the reload")
        self.assertIn("font-variant-numeric: tabular-nums",
                      (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8"))

    def test_the_routes_exist_and_the_clients_call_them(self) -> None:
        for route in ("/v1/models", "/v1/harness/{driver}/models",
                      "/v1/bots/{profile}/usage", "/v1/usage"):
            self.assertIn(f'"{route}"', MAIN, route)
            self.assertIn(".route(", MAIN)
        # …and each one is routed, not merely mentioned in a comment.
        routes = re.findall(r'\.route\(\s*"([^"]+)"', MAIN)
        for route in ("/v1/models", "/v1/harness/{driver}/models",
                      "/v1/bots/{profile}/usage", "/v1/usage"):
            self.assertIn(route, routes, route)
        self.assertIn("v1/models?bot=", POINTER)
        self.assertIn("v1/bots/\\(escaped)/usage", POINTER)
        self.assertIn("func modelCatalogue(bot: String) async throws -> ModelCatalog", POINTER)
        self.assertIn("func botUsage(bot: String) async throws -> BotUsage", POINTER)


class TheMatrixNamesTheNewRoutes(unittest.TestCase):
    def rows(self) -> list[str]:
        return [line for line in MATRIX.splitlines() if line.lstrip().startswith("|")]

    def test_the_picker_row_is_host_and_names_the_catalogue(self) -> None:
        rows = [row for row in self.rows() if "model picker" in row.lower()]
        self.assertTrue(rows, "the matrix has no row for the composer's model picker")
        row = rows[0]
        self.assertIn("`GET /v1/models`", row)
        self.assertIn("`GET /v1/harness/{driver}/models`", row)
        self.assertIn("`PATCH /v1/bots/{profile}`", row)
        cells = [cell.strip() for cell in row.strip().strip("|").split("|")]
        self.assertTrue(cells[4].startswith("host"), cells[4])
        self.assertNotIn("engineOnly", row)

    def test_the_counter_row_names_the_usage_routes(self) -> None:
        rows = [row for row in self.rows() if "token counter" in row.lower()]
        self.assertTrue(rows, "the matrix has no row for the token counter")
        row = rows[0]
        self.assertIn("`GET /v1/bots/{profile}/usage`", row)
        self.assertIn("`GET /v1/usage`", row)
        self.assertNotIn("engineOnly", row)

    def test_no_model_row_says_engine_only_for_the_catalogue_or_the_pin(self) -> None:
        for row in self.rows():
            lowered = row.lower()
            if "engineOnly" not in row:
                continue
            # The catalogue and the pin are the host's now; an engineOnly row's *route cell* may
            # not claim them (the state cell may well name the host's route as the alternative).
            cells = [cell.strip() for cell in row.strip().strip("|").split("|")]
            self.assertNotIn("`GET /v1/models`", cells[3], cells[0])
            self.assertNotIn("catalogue to choose from", lowered, cells[0])

    def test_the_web_row_names_the_page_route(self) -> None:
        rows = [row for row in self.rows() if "/app/bots/{bot}/model" in row]
        self.assertTrue(rows, "the page's picker has no row")
        self.assertIn("web (server-rendered)", rows[0])


class TheDocsSayWhatWasBuilt(unittest.TestCase):
    def test_the_apps_doc_covers_the_picker_and_the_counter(self) -> None:
        for needle in ("The model pill, the picker and the token counter",
                       "PATCH /v1/bots/<bot>", "GET /v1/models?bot=",
                       "GET /v1/bots/<bot>/usage",
                       "the composer shows context used out of the model's window"):
            self.assertIn(needle, APPS_DOC)

    def test_the_harness_doc_covers_the_catalogue_and_the_usage_frame(self) -> None:
        for needle in ("## The model catalogue", "driver-models", "driver-config", "builtin",
                       "### What a turn cost", "session_total_tokens"):
            self.assertIn(needle, HARNESS_DOC)
        # The fallback is documented as a stub, not as a catalogue.
        self.assertIn("`\"authoritative\": false`", HARNESS_DOC.replace("**", ""))


class TheRustSurfacesAgree(unittest.TestCase):
    def test_the_catalogue_route_and_the_validator_share_one_reader(self) -> None:
        # `check_model` and the route both read `catalogue(...)`: one discovery order, one answer.
        self.assertIn("pub fn catalogue(dune_home: &FsPath, driver: &str) -> Catalogue", CATALOGUE)
        self.assertIn("let catalogue = catalogue(dune_home, driver);", CATALOGUE)
        self.assertIn("catalogue(&st.home, &driver)", CATALOGUE)

    def test_the_usage_routes_read_the_store_the_turns_write(self) -> None:
        self.assertIn("st.store.usage_for_bot(&bot)", USAGE)
        self.assertIn("st.store.usage_by_bot()", USAGE)
        self.assertIn("st.store.latest_turn_usage(", USAGE)
        self.assertIn("usage_for_conversation", USAGE)


if __name__ == "__main__":
    unittest.main()
