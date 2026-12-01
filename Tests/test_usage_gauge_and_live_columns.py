"""The composer's context gauge, and the two model columns that could not be set.

Two complaints from the shipped 0.1.715 build, measured on a live host with no engine behind it:

* **The counter was the wrong number.** It read `2.0M Tokens` — the conversation's lifetime sum — where
  the owner's other client shows a context gauge, `used of window` (`500k/1M`). The sum was answering
  a question nobody asked. It is now the gauge: the newest turn's occupancy over the model's own
  context window, `0/1M` before the first turn, fixed width and tabular digits so a landing number
  moves no layout. The lifetime total moved to the tooltip and the accessibility label.
* **Effort and the aux/vision model could not be chosen.** Every row of the Effort column was inert
  with `The bot's config could not be read.` beneath it, and `AUX · VISION MODEL` sat on
  `Reading the bot's config...`. Both reads went to `GET /v1/bots/{bot}/model-settings`, an engine
  route a harness host does not serve. The host now answers it from the bot's binding and writes
  through `PATCH /v1/bots/{bot}` (`bot_admin::edit`), so both columns are live.

What each guard is for:

* **One number, three surfaces.** The Mac, the iPhone and the web page all print `used/window`. Three
  formatters would be three answers, and the web page already had its own.
* **Nothing invented.** The numerator is the host's `context.used` (the newest turn's
  `input_tokens + output_tokens`); the denominator is the host's `context_window` from the driver's
  own registry. `nil` prints no denominator rather than a made-up `1M`.
* **No layout jump.** `0/1M` and `123k/1M · +1.2k` must occupy one box: a fixed frame on the apps, a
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
CATALOGUE = (ROOT / "Sources" / "DuneKit" / "GatewayClient.swift").read_text(encoding="utf-8")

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


class TheCounterIsAUsedOfWindowGauge(unittest.TestCase):
    """`123k/1M`, not `2.0M Tokens`."""

    def test_the_row_prints_the_pair_not_the_total(self) -> None:
        body = code(ROW)
        self.assertIn("SessionLine.occupancy(used: used, limit: limit, turn: turn)", body,
                      "the visible number is used/window")
        self.assertNotIn("count = SessionLine.tokens(", body,
                         "the lifetime total was the shipped bug: it must not reach the text")

    def test_the_gauge_is_the_two_numbers_from_the_host(self) -> None:
        self.assertIn('return "\\(TokenCount.short(used))/\\(TokenCount.short(limit))"', PILL)
        # With no window there is no denominator — and never a guessed one.
        self.assertIn("guard let limit, limit > 0 else { return TokenCount.short(used) }", PILL)
        # The turn that just landed rides beside it, and only while it is news.
        self.assertIn('return "\\(gauge) · +\\(TokenCount.short(turn))"', PILL)

    def test_before_any_turn_it_reads_zero_of_the_window(self) -> None:
        self.assertIn("SessionLine.occupancy(used: 0, limit: limit, turn: turn)", ROW)
        self.assertIn("public static let noCountYet = \"0\"", PILL)

    def test_it_cannot_move_when_a_number_lands(self) -> None:
        body = code(ROW)
        self.assertIn(".monospacedDigit()", body)
        self.assertIn(".frame(width: Self.gaugeWidth, alignment: .trailing)", body,
                      "a fixed box, right-aligned: the edge the eye tracks never moves")

    def test_the_session_total_moved_to_the_tooltip_and_the_label(self) -> None:
        body = code(ROW)
        self.assertIn("SessionLine.tokens(session: session, turn: nil)", body,
                      "the total is still available, on hover")
        self.assertIn(".help(tooltip)", body)
        self.assertIn("accessibilityLabel(Self.accessibility(gauge: gauge, total: session, turn: turn))",
                      body)
        label = ROW.split("private static func accessibility(gauge: String, total: Int?, turn: Int?) -> String {", 1)[1]
        self.assertIn("tokens spent in this conversation", label,
                      "VoiceOver hears the gauge *and* the total, both named")

    def test_one_million_prints_as_one_m_not_one_point_zero(self) -> None:
        # A real window is 1 048 576. `1.0M` beside `123k` reads as a different unit.
        self.assertIn("(Double(tokens) / 1_000_000 * 10).rounded() / 10", TOKENS)

    def test_the_host_sends_both_numbers(self) -> None:
        self.assertIn('"used": used', USAGE)
        self.assertIn('"window": window', USAGE)
        self.assertIn('part("input_tokens") + part("output_tokens")', USAGE,
                      "the numerator is the newest turn's prompt plus its answer")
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
        self.assertIn("contextWindow: (object[\"context_window\"] as? Int)", CLIENT)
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
        # The read: a bot with a binding answers from it before the engine is consulted.
        self.assertIn("if let Some(bound) = load_binding_bot(&st, &profile)? {", SETTINGS_RS)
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
