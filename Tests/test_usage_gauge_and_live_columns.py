"""The composer's context gauge, and the two model columns that could not be set.

Two complaints from the shipped 0.1.715 build, measured on a live host with no engine behind it:

* **The counter was the wrong number.** It read `2.0M Tokens` — the conversation's lifetime sum — where
  the owner's other client shows a context gauge, `used of window` (`500k/1M`). The sum was answering
  a question nobody asked. It is now the gauge: the newest turn's occupancy over the model's own
  context window, `0/1M` before the first turn, fixed width and tabular digits so a landing number
  moves no layout. The lifetime total moved to the tooltip and the accessibility label.
* **The `+N` tail was noise.** The next pass put the turn that landed beside the gauge
  (`263k/1M · +150k`, shipped in 0.1.718). That tail is the frame's `input_tokens + output_tokens`, and
  a cached prompt re-reads the whole conversation, so it read as a context that had grown by half a
  million. It is gone from every surface: the row prints `used/limit` and nothing else, and the turn's
  own tokens join the lifetime total in the tooltip.
* **Effort and the aux/vision model could not be chosen.** Every row of the Effort column was inert
  with `The bot's config could not be read.` beneath it, and `AUX · VISION MODEL` sat on
  `Reading the bot's config...`. Both reads went to `GET /v1/bots/{bot}/model-settings`, an engine
  route a harness host does not serve. The host now answers it from the bot's binding and writes
  through `PATCH /v1/bots/{bot}` (`bot_admin::edit`), so both columns are live.

What each guard is for:

* **One number, three surfaces.** The Mac, the iPhone and the web page all print `used/window`. Three
  formatters would be three answers, and the web page already had its own.
* **One number, not two.** No surface prints a `+` delta on the row: a delta beside a gauge is a
  second number answering a different question (this frame's tokens, cache re-read included).
* **Nothing invented.** The numerator is the host's `context.used` — the engine's own `used` from a
  `usage_update` when it sends one, else the newest turn's prompt (`input_tokens` alone, never
  `input + output`); the denominator is the host's `context_window` from the driver's own registry.
  `nil` prints no denominator rather than a made-up `1M`.
* **No layout jump.** `0/1M` and `999k/1M` must occupy one box: a fixed frame on the apps, a
  `min-width` in `ch` on the page, tabular digits everywhere.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

ROW = (ROOT / "Sources" / "DuneUI" / "ComposerSessionRow.swift").read_text(encoding="utf-8")
PILL = (ROOT / "Sources" / "DuneUI" / "ComposerModelPill.swift").read_text(encoding="utf-8")
TOKENS = (ROOT / "Sources" / "DuneUI" / "TokenCount.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "EndlessSessionPointer.swift").read_text(encoding="utf-8")
# The catalogue's one decode lives on `ModelCatalog` itself (`ClientModels.swift`), shared by
# `GET /v1/models?bot=` and `GET /v1/providers/{id}/models`.
GATEWAY = (ROOT / "Sources" / "DuneKit" / "ClientModels.swift").read_text(encoding="utf-8")
CATALOGUE = (ROOT / "Sources" / "DuneKit" / "ClientModels.swift").read_text(encoding="utf-8")

MAC_BAR = (ROOT / "Apps" / "DuneMac" / "Conversation" / "MacComposerBar.swift").read_text(encoding="utf-8")
PHONE_SCREEN = (ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift").read_text(encoding="utf-8")
MAC_SHEET = (ROOT / "Apps" / "DuneMac" / "Views" / "MacModelSheet.swift").read_text(encoding="utf-8")
PHONE_SHEET = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotModelSheet.swift").read_text(encoding="utf-8")

WEB_MOD = (ROOT / "duned" / "src" / "web" / "mod.rs").read_text(encoding="utf-8")
WEB_JS = (ROOT / "duned" / "src" / "web" / "assets.rs").read_text(encoding="utf-8")
WEB_CSS = (ROOT / "duned" / "assets" / "web" / "app.css").read_text(encoding="utf-8")

USAGE = (ROOT / "duned" / "src" / "usage.rs").read_text(encoding="utf-8")
CATALOGUE_RS = (ROOT / "duned" / "src" / "model_catalogue.rs").read_text(encoding="utf-8")
SETTINGS_RS = (ROOT / "duned" / "src" / "model_settings.rs").read_text(encoding="utf-8")
ADMIN_RS = (ROOT / "duned" / "src" / "bot_admin.rs").read_text(encoding="utf-8")
BINDING_RS = (ROOT / "duned" / "src" / "harness" / "binding.rs").read_text(encoding="utf-8")


def code(text: str) -> str:
    """The source with its `//` comments stripped: a guard about code must not read prose."""
    return "\n".join(line.split("//", 1)[0] for line in text.splitlines())


def between(text: str, start: str, end: str) -> str:
    """The slice from `start` up to the next `end`. Fails loudly rather than returning junk."""
    begin = text.index(start) + len(start)
    return text[begin:text.index(end, begin)]


class TheCounterIsAUsedOfWindowGauge(unittest.TestCase):
    """`123k/1M`, not `2.0M Tokens` — and not `123k/1M · +150k` either."""

    def test_the_row_prints_the_pair_and_nothing_beside_it(self) -> None:
        body = code(ROW)
        self.assertIn("SessionLine.context(used: used, limit: limit)", body,
                      "the visible number is used/window, from the one formatter")
        self.assertNotIn("count = SessionLine.tokens(", body,
                         "the lifetime total was the shipped bug: it must not reach the text")
        gauge = between(body, "private var gauge: String {", "\n    }")
        self.assertNotIn("turn", gauge,
                         "the turn's own tokens are the tooltip's, not the row's: a `+N` here is "
                         "dominated by the prompt's cache re-read and reads as growth")
        self.assertNotIn("+", gauge, "a gauge is one number")

    def test_the_gauge_is_the_two_numbers_from_the_host(self) -> None:
        self.assertIn('return "\\(TokenCount.short(used))/\\(TokenCount.short(limit))"', PILL)
        # With no window there is no denominator — and never a guessed one.
        self.assertIn("guard let limit, limit > 0 else { return TokenCount.short(used) }", PILL)
        # The pair is the whole of it: the `· +N` wrapper was deleted, so there is one formatter for
        # the row and no second spelling of the same two numbers.
        self.assertNotIn("func occupancy(", PILL)
        pair = between(code(PILL), "public static func context(used: Int?, limit: Int?) -> String? {",
                       "\n    }")
        self.assertNotIn("turn:", pair, "the pair has no turn argument")
        self.assertNotIn('"+"', pair)

    def test_before_any_turn_it_reads_zero_of_the_window(self) -> None:
        self.assertIn("SessionLine.context(used: used, limit: limit) ?? SessionLine.unknownCount", ROW)
        self.assertIn('public static let unknownCount = "—"', PILL)

    def test_it_cannot_move_when_a_number_lands(self) -> None:
        body = code(ROW)
        self.assertIn(".monospacedDigit()", body)
        self.assertIn(".frame(width: gaugeWidth, alignment: .trailing)", body,
                      "a fixed box, right-aligned: the edge the eye tracks never moves")

    def test_the_session_total_and_the_turn_moved_to_the_tooltip_and_the_label(self) -> None:
        body = code(ROW)
        self.assertIn("SessionLine.tokens(session: session, turn: nil)", body,
                      "the total is still available, on hover")
        self.assertIn(".help(tooltip)", body)
        self.assertIn('used == nil', body)
        self.assertIn('"Context usage not reported"', body,
                      "an unreported context is spoken as unknown, not as zero")
        self.assertIn("Self.accessibility(gauge: gauge, used: used, total: session, turn: turn)",
                      body)
        tooltip = between(ROW, "private var tooltip: String {", "\n    }")
        self.assertIn("tokens in the last turn", tooltip,
                      "the turn's own tokens are named where they answer a question")
        self.assertIn("spent since it started", tooltip, "and so is the conversation's sum")
        label = ROW.split("private static func accessibility(gauge: String, used: Int?, total: Int?, turn: Int?) -> String {", 1)[1]
        self.assertIn("tokens spent in this conversation", label,
                      "VoiceOver hears the gauge *and* the total, both named")
        self.assertIn("plus \\(TokenCount.short(turn)) this turn", label,
                      "and the turn, which the row no longer prints")

    def test_one_million_prints_as_one_m_not_one_point_zero(self) -> None:
        # A real window is 1 048 576. `1.0M` beside `123k` reads as a different unit.
        self.assertIn("(Double(tokens) / 1_000_000 * 10).rounded() / 10", TOKENS)

    def test_the_host_sends_both_numbers(self) -> None:
        self.assertIn('"used": used', USAGE)
        self.assertIn('"window": window', USAGE)
        self.assertIn('turn.get("input_tokens").and_then(Value::as_i64)', USAGE,
                      "the numerator is the newest turn's prompt — the context the engine was "
                      "handed, not its prompt plus its answer — and it is null when no turn "
                      "reported one, so a silent driver is not drawn as an empty window")
        self.assertNotIn('part("output_tokens")', USAGE,
                         "the answer is the generation, not the context: adding it is the bug")
        self.assertIn("context_window(home, b.driver.id, model.as_deref())", USAGE)


class AllThreeSurfacesPrintTheSameGauge(unittest.TestCase):
    def test_the_mac_and_the_phone_feed_the_row_from_the_model(self) -> None:
        for source, name in ((MAC_BAR, "the Mac's composer bar"),
                             (PHONE_SCREEN, "the phone's screen")):
            self.assertIn("used: model.contextUsed", source, name)
            self.assertIn("limit: model.contextMax", source, name)

    def test_the_model_has_the_gauge_from_the_host(self) -> None:
        # `GET /v1/bots/{bot}/usage` now answers `context: {used, window}`; the catalogue answers the
        # window for the model itself, which is what draws `0/1M` before the first turn.
        self.assertIn("ContextOccupancy.decode(object[\"context\"])", CLIENT)
        self.assertIn('(object["context_window"] as? Int)', GATEWAY)
        self.assertIn("claimContextUsage(used: occupancy.used,", MODEL)
        self.assertIn("applyCatalogueWindow(catalogue)", MODEL)
        self.assertIn("contextMax = window", MODEL)

    def test_the_turn_frame_carries_the_same_two_fields(self) -> None:
        for source in ((ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8"),
                       (ROOT / "duned" / "src" / "web" / "turn.rs").read_text(encoding="utf-8")):
            self.assertIn('"context_used"', source)
            self.assertIn('"context_max"', source,
                          "the engine's own field names, so one decoder reads both hosts")

    def test_the_web_page_prints_used_over_window(self) -> None:
        self.assertIn('format!("{}/{}", count_short(used), count_short(limit as i64))', WEB_MOD)
        self.assertIn("data-window=(window.unwrap_or(0))", WEB_MOD)
        self.assertIn("let gauge_title = match window {", WEB_MOD)
        # The lifetime total is in the tooltip, not the visible number.
        self.assertNotIn('(count_short(total)) " Tokens"', WEB_MOD)
        self.assertIn("spent since it started", WEB_MOD,
                      "the lifetime total is on the tooltip, not in the visible number")

    def test_the_page_updates_the_gauge_without_a_reload(self) -> None:
        self.assertIn("function setContext(used, window)", WEB_JS)
        self.assertIn('setContext(event.usage.context_used, event.usage.context_max)', WEB_JS)
        self.assertNotIn('shortCount(value) + " Tokens"', WEB_JS)

    def test_the_page_box_does_not_jump(self) -> None:
        self.assertIn("font-variant-numeric: tabular-nums", WEB_CSS)
        self.assertIn("min-width: 6.5ch", WEB_CSS)
        self.assertIn("Math.round((value / 1000000) * 10) / 10", WEB_JS,
                      "1 048 576 is `1M`, not `1.0M`, on the page too")


class NoSurfacePrintsATurnDeltaOnTheRow(unittest.TestCase):
    """`263k/1M`, never `263k/1M · +150k`.

    The tail was the frame's `input_tokens + output_tokens`. A cached prompt re-reads the whole
    conversation, so on a real turn the tail is mostly cache and the pair read as if the context had
    grown by half a million tokens. Both surfaces now print the pair and nothing else; the turn's own
    tokens live with the lifetime total in the tooltip.
    """

    def test_the_apps_row_prints_no_plus_and_no_turn(self) -> None:
        body = code(ROW)
        self.assertNotIn("· +", body, "no `· +N` tail on the row")
        self.assertNotIn('"+"', body, "a delta would be a literal `+` in the drawn string")
        # The only `Text` in the body is the gauge, so nothing else can be appended beside it.
        self.assertEqual(body.count("Text("), 1)
        self.assertIn("Text(gauge)", body)

    def test_the_page_prints_no_plus_and_no_turn(self) -> None:
        gauge = between(WEB_MOD, "let gauge = match window {", "\n    };")
        self.assertNotIn('"+"', gauge, "the pair is two counts and a slash, nothing else")
        self.assertIn('None => count_short(used)', gauge)
        # The element's content is the pair, whole: no second span, no tail.
        span = between(WEB_MOD, 'span class="tokens" id="session-tokens"', "(gauge)")
        self.assertNotIn('"+"', span)
        self.assertNotIn("turn", span.replace("turns", ""))
        # …and the script that moves it on a frame writes the same pair.
        script = between(WEB_JS, "function setContext(used, window) {", "\n  }")
        self.assertNotIn('"+"', script)
        self.assertIn('shortCount(used) + "/" + shortCount(limit)', script)
        self.assertIn(": shortCount(used)", script, "no window: the count alone")

    def test_the_tooltip_still_carries_the_turn_and_the_total(self) -> None:
        tooltip = between(ROW, "private var tooltip: String {", "\n    }")
        self.assertIn("tokens in the last turn", tooltip)
        self.assertIn("TokenCount.short(turn)", tooltip)
        self.assertIn("spent since it started", tooltip)
        # The page's title carries the same two, in the host's own integers.
        title = between(WEB_MOD, "let gauge_title = match window {", "\n    };")
        self.assertIn("spent since it started", title)
        self.assertIn("{input} in, {output} out", title)

    def test_a_missing_window_does_not_fabricate_one(self) -> None:
        # The one formatter, the page and its script each print the count alone rather than against
        # an invented `1M`.
        self.assertIn("guard let limit, limit > 0 else { return TokenCount.short(used) }", PILL)
        self.assertIn("None => count_short(used)", WEB_MOD)
        self.assertIn('limit > 0 ? shortCount(used) + "/" + shortCount(limit) : shortCount(used)', WEB_JS)
        row = between(code(ROW), "private var gauge: String {", "\n    }")
        self.assertIn("SessionLine.context(used: used, limit: limit)", row,
                      "a missing window is the formatter's business: the row names no default")
        self.assertNotIn("1_000_000", row)
        self.assertNotIn("1M", row)


class BothColumnsAreSelectable(unittest.TestCase):
    """Effort and the aux/vision model, on a host with no engine."""

    def test_the_macs_effort_column_is_always_a_door(self) -> None:
        column = MAC_SHEET.split("private var effortColumn: some View {", 1)[1]
        column = column.split(".frame(width: 150, alignment: .leading)", 1)[0]
        self.assertNotIn("settings == nil", code(column),
                         "an unread setting must not disable the write")
        self.assertIn(".disabled(busy)", code(column))
        self.assertIn("let isChosen = settings.map { $0.effort == level.id } ?? false", column,
                      "the current level ticks, and an unread one ticks nothing")
        self.assertIn('accessibilityIdentifier("effortLevel.', column)

    def test_the_macs_inert_state_is_gone(self) -> None:
        self.assertNotIn("The bot's config could not be read.", MAC_SHEET)

    def test_the_macs_aux_column_is_always_a_door(self) -> None:
        self.assertIn('auxChoice(label: "Inherit the bot\'s model", provider: "auto", model: ""',
                      MAC_SHEET)
        aux = MAC_SHEET.split("private func auxChoice(", 1)[1].split("private func auxModelRow", 1)[0]
        self.assertIn(".disabled(busy)", code(aux))
        self.assertNotIn("settings == nil", code(aux))
        rows = MAC_SHEET.split("private func auxModelRow(", 1)[1]
        self.assertNotIn("settings == nil", code(rows))

    def test_the_phones_two_rows_are_doors_that_tick_the_current_value(self) -> None:
        # The effort row leads to the sheet's own level list and ticks the level the host named.
        self.assertIn("levels: settings?.efforts ?? BotModelSettings.standardEfforts", PHONE_SHEET)
        self.assertIn("current: settings?.effort)", PHONE_SHEET)
        self.assertIn("if current == level.id {", PHONE_SHEET)
        # …and the aux list leads with inherit, ticking it until the host says otherwise.
        self.assertIn('Text("Inherit the bot\'s model").foregroundStyle(Tokens.textPrimary)',
                      PHONE_SHEET)
        self.assertIn("if current?.visionInherits != false {", PHONE_SHEET)
        self.assertIn("current?.visionProvider == option.provider", PHONE_SHEET)
        self.assertNotIn("Reading the bot's config…", PHONE_SHEET)

    def test_a_write_failure_shows_the_hosts_sentence(self) -> None:
        # Not "the host refused the shared conversation (422)": the sheet prints the host's own words.
        self.assertIn("public struct BotSettingsRefusal", CLIENT)
        self.assertIn("catch Failure.rejected(_, let detail) {\n            throw Self.settingsRefusal(detail)",
                      CLIENT.replace("\r", ""))
        for sheet in (MAC_SHEET, PHONE_SHEET):
            self.assertIn("self.error = error.localizedDescription", sheet)


class TheHostAnswersBothColumnsFromTheBinding(unittest.TestCase):
    """No engine: the effort level and the aux model live in `binding.json`."""

    def test_the_binding_carries_both_fields_beside_the_model(self) -> None:
        binding = BINDING_RS.split("pub struct Binding {", 1)[1].split("\n}", 1)[0]
        self.assertIn("pub effort: Option<String>", binding)
        self.assertIn("pub aux_model: Option<String>", binding)

    def test_the_model_settings_route_reads_and_writes_the_binding(self) -> None:
        # The read: a bot with a binding answers from it; a bot without one is not a bot this
        # host runs, and the route says so instead of falling back to a deleted engine.
        self.assertIn("let bound = load_binding_bot(&st, &profile)?", SETTINGS_RS)
        self.assertIn(".ok_or_else(|| bad(StatusCode::NOT_FOUND, \"no such bot\"))?", SETTINGS_RS)
        self.assertIn("return Ok(Json(binding_view(&bound)))", SETTINGS_RS)
        # The write: the same function `PATCH /v1/bots/{bot}` calls — one file, one set of checks.
        self.assertIn("if binding::has_binding_file(&st.home, &profile) {", SETTINGS_RS)
        self.assertIn("crate::bot_admin::edit(&st.home, &profile, &edit)", SETTINGS_RS)

    def test_the_route_answers_the_shape_the_apps_decode(self) -> None:
        view = SETTINGS_RS.split("fn binding_view(bound: &binding::BoundBot) -> Value {", 1)[1]
        view = view.split("\n}", 1)[0]
        for field in ('"effort"', '"efforts"', '"vision"', '"vision_provider"',
                      '"vision_model"', '"aux_model"'):
            self.assertIn(field, view)
        self.assertIn('"auto".to_string()', view, "no aux model is the apps' word for inherit")

    def test_inherit_is_accepted_and_is_not_stored_as_a_model(self) -> None:
        self.assertIn('pub const AUX_INHERIT: &str = "inherit";', BINDING_RS)
        check = ADMIN_RS.split("fn check_aux_model(", 1)[1].split("fn check_persona", 1)[0]
        self.assertIn("value.eq_ignore_ascii_case(binding::AUX_INHERIT)", check)
        self.assertIn("crate::model_catalogue::check_model(home, driver, Some(value))", check,
                      "anything else is a model id the catalogue checks")

    def test_the_effort_levels_are_the_ones_the_sheet_draws(self) -> None:
        levels = ADMIN_RS.split("pub const EFFORTS: [&str; 8] =", 1)[1].split("];", 1)[0]
        for level in ("minimal", "low", "medium", "high", "xhigh", "max", "ultra", "none"):
            self.assertIn(f'"{level}"', levels)
        # The sheet's own vocabulary, which is what the column draws.
        settings = (ROOT / "Sources" / "DuneKit" / "BotModelSettings.swift").read_text(encoding="utf-8")
        for label in ("Provider default", "Minimal", "Low", "Medium", "High",
                      "Extra high", "Max", "Ultra", "Off"):
            self.assertIn(f'label: "{label}"', settings)

    def test_an_unknown_level_is_refused_with_the_list(self) -> None:
        self.assertIn('`{effort}` is not an effort level (one of: {})', ADMIN_RS)
        self.assertIn("EFFORTS.join(\", \")", ADMIN_RS)

    def test_the_window_comes_from_the_drivers_own_registry(self) -> None:
        # models.dev's `limit.context`, from the JSON file or from the driver's own SQLite kv store —
        # and `None` when the driver never stated one.
        self.assertIn('for key in ["context", "context_window", "contextWindow", "context_length", "input"]',
                      CATALOGUE_RS)
        self.assertIn('const REGISTRY_KEY: &str = "models-dev:v4:catalog";', CATALOGUE_RS)
        self.assertIn("SQLITE_OPEN_READ_ONLY", CATALOGUE_RS, "the driver owns that file")
        self.assertIn('"context_window": context,', CATALOGUE_RS)

    def test_the_catalogue_is_warmed_at_boot(self) -> None:
        # The first `opencode models --standalone` in a fresh container needs longer than any sheet
        # would wait; the warm task pays it before the owner opens the picker.
        self.assertIn("crate::model_catalogue::warm(&warm_home)", (ROOT / "duned" / "src" / "main.rs")
                      .read_text(encoding="utf-8"))
        self.assertIn("pub fn warm(dune_home: &FsPath) {", CATALOGUE_RS)
        self.assertIn("const CLI_TIMEOUT: Duration = Duration::from_secs(8);", CATALOGUE_RS)


class TheDeadStateIsGoneEverywhere(unittest.TestCase):
    def test_no_surface_still_claims_the_config_could_not_be_read(self) -> None:
        for path in ROOT.joinpath("Apps").rglob("*.swift"):
            with self.subTest(file=str(path.relative_to(ROOT))):
                text = path.read_text(encoding="utf-8")
                self.assertNotIn("The bot's config could not be read.", text)
                self.assertNotIn("Reading the bot's config…", text)


if __name__ == "__main__":
    unittest.main()
