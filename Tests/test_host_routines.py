"""Routines are the host's own: the routes, the grammar, the two sheets, and one fallback.

The host grew a scheduler (`duned/src/routines_host.rs`), so a routine is no longer only the
engine's `cron.manage` translated through the per-bot proxy. What this file pins, and why each
piece needs pinning:

**1. The routes and their shapes.** Five verbs on the global prefix (`/v1/routines`,
`/v1/routines/{id}`, `/v1/routines/{id}/run`), a row that is a *summary* — the prompt is the bot's
own instruction and never rides the wire — and refusals that carry a sentence in `detail` rather
than a status code with no words.

**2. The grammar's refusals.** A schedule is either one of four forms or it does not exist. The
refusal has to name the forms, in a sentence, at create time: a stored schedule that quietly never
fires is the failure mode, and a 422 with `invalid schedule` is the other.

**3. The ＋, run-now and delete on *both* sheets.** The phone's Routines sheet and the Mac's panel
are separate files with separate shells, so each is checked for the same three affordances — and
for the shells that wire them to the model.

**4. The host-first precedence, in one place.** `HostRoute.routines` says the host serves routines;
the app asks `/v1/routines` and falls back to the per-bot engine route on exactly two refusals —
`engine_only` and `404` — because every other failure is the host's own answer. That predicate
exists once, and all four fallible verbs ask it.

**5. The Mac panel no longer prints `the host refused the turn (503)`.** That string is what a
generic failure prints (`BotEventsClient.swift`); an engine-only answer is an explanation, and the
panel draws it as content the way the phone's sheet already did.

Swift and Rust do not build on this host, so these read the sources: comments are stripped first,
because a guard a comment can satisfy is not a guard.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(path: str) -> str:
    return (ROOT / path).read_text(encoding="utf-8")


def code(text: str) -> str:
    """The file with comments removed, so only real code can satisfy a check."""
    without_blocks = re.sub(r"/\*.*?\*/", "", text, flags=re.S)
    return "\n".join(line.split("//", 1)[0] for line in without_blocks.splitlines())


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one of them is gone."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


def balanced(source: str, start: str) -> str:
    """`start` and the brace-balanced block it opens — the conditional itself, no more.

    A naive `split("}")` stops at the first closing brace, which is inside a closure; this walks
    the depth instead, so "is Done inside this condition?" is a question with an answer.
    """
    if start not in source:
        return ""
    index = source.index(start)
    cursor = source.index("{", index) + 1
    depth = 1
    while cursor < len(source) and depth:
        if source[cursor] == "{":
            depth += 1
        elif source[cursor] == "}":
            depth -= 1
        cursor += 1
    return source[index:cursor]


HOST = code(read("duned/src/routines_host.rs"))
HOST_TURN = code(read("duned/src/harness_turn.rs"))
SCHEDULE = code(read("duned/src/routines_schedule.rs"))
MAIN = code(read("duned/src/main.rs"))
POINTER = code(read("Sources/DuneKit/EndlessSessionPointer.swift"))
HOST_ROUTE = code(read("Sources/DuneKit/HostRoute.swift"))
MODEL = code(read("Sources/DuneAppKit/AppModel.swift"))
PHONE = code(read("Sources/DuneUI/BotRoutinesSheet.swift"))
MAC = code(read("Apps/DuneMac/Workspace/MacBotRoutinesSheet.swift"))
PHONE_SHELL = code(read("Apps/DuneMobile/Views/ConversationScreen.swift"))
MAC_SHELL = code(read("Apps/DuneMac/Workspace/WorkspaceRoot.swift"))
MATRIX = read("docs/FEATURE_MATRIX.md")
APPS = read("docs/APPS.md")
CHANGELOG = read("CHANGELOG.md")


class TheRoutesAndTheirShapes(unittest.TestCase):
    """The store is served on the global prefix, and a row is a summary."""

    def test_the_five_verbs_are_registered(self) -> None:
        self.assertIn('"/v1/routines",\n            get(routines_host::list_routines)'
                      '.post(routines_host::create_routine),', MAIN)
        self.assertIn('"/v1/routines/{id}"', MAIN)
        self.assertIn("patch(routines_host::patch_routine).delete(routines_host::delete_routine)",
                      MAIN)
        self.assertIn('"/v1/routines/{id}/run", post(routines_host::run_routine)', MAIN)
        # The engine's per-bot proxy is still registered: it is the fallback, not a casualty.
        self.assertIn('"/v1/bots/{profile}/routines"', MAIN)

    def test_the_row_is_a_summary_and_never_carries_the_prompt(self) -> None:
        row = block(HOST, "fn routine_row(routine: &Routine) -> Value {", "fn next_instant(")
        self.assertTrue(row, "the row builder is gone")
        for key in ('"id"', '"bot"', '"name"', '"schedule"', '"timezone"', '"next_run_at"',
                    '"last_run_at"', '"last_status"', '"last_error"', '"paused"',
                    '"completed"', '"runs"'):
            with self.subTest(key=key):
                self.assertIn(key, row)
        # The prompt is the bot's own instructions: a list of when this bot runs never needs it.
        self.assertNotIn('"prompt"', row)
        # The app's own words for the two ends of a routine's life.
        self.assertIn('"paused": !routine.enabled', row)
        self.assertIn('"completed": completed', row)

    def test_the_create_body_takes_the_forms_own_fields(self) -> None:
        create = block(HOST, "pub struct RoutineCreate {", "/// `POST /v1/routines`")
        self.assertTrue(create, "the create body is gone")
        for field in ("pub bot: String", "pub name: Option<String>", "pub prompt: Option<String>",
                      "pub schedule: String", "pub timezone: Option<String>",
                      "pub enabled: Option<bool>", "pub paused: Option<bool>",
                      "pub skills: Option<Vec<String>>", "pub script: Option<String>"):
            with self.subTest(field=field):
                self.assertIn(field, create)
        # The form's "start paused" spelling is honoured, and it loses to an explicit `enabled`.
        self.assertIn("body.enabled.unwrap_or(!body.paused.unwrap_or(false))", HOST)

    def test_every_refusal_is_one_sentence_in_detail(self) -> None:
        # One shape for a refusal: a status and a `detail` a sheet can print verbatim.
        self.assertIn('Json(json!({ "detail": msg.into() }))', HOST)
        # And the shapes the client decodes: `{routine: row}` and `{id, deleted}`.
        self.assertIn('Ok(Json(json!({ "routine": row })))', HOST)
        self.assertIn('Ok(Json(json!({ "id": id, "deleted": true })))', HOST)

    def test_the_store_is_private_and_written_atomically(self) -> None:
        # A half-written roster is every routine lost: temporary file, 0600, one rename.
        self.assertIn(".mode(0o600)", HOST)
        self.assertIn("Permissions::from_mode(0o600)", HOST)
        self.assertIn("std::fs::rename(&temporary, &self.path)", HOST)
        self.assertIn('const ROUTINES_FILE', HOST)

    def test_one_fire_at_a_time_per_routine(self) -> None:
        self.assertIn("pub fn claim_inflight(id: &str) -> bool {", HOST)
        self.assertIn("pub fn release_inflight(id: &str) {", HOST)
        # Run-now refuses a second concurrent fire of *the same routine* with a sentence and a 409.
        run = block(HOST, "pub async fn run_routine(", "// ----")
        self.assertIn("StatusCode::CONFLICT", run)
        self.assertIn("already firing", run)

    def test_a_busy_bot_queues_the_fire_instead_of_losing_the_day(self) -> None:
        # A taken *bot* slot is not an error: the fire is queued for when that turn ends, inside a
        # bounded window, and the run -- if it happens -- is recorded late with its delay.
        self.assertIn("fn wait_and_fire(", HOST)
        self.assertIn("queued until this bot's turn ends", HOST)
        self.assertIn("QueueStep::Expire", HOST)
        self.assertIn('"skipped"', HOST)
        self.assertIn('"routines_refused"', HOST)
        self.assertIn("pub const QUEUE_WINDOW_SECS: i64 = 30 * 60;", HOST)
        run = block(HOST, "pub async fn run_routine(", "// ----")
        self.assertIn('"accepted_queued"', run)
        # The old sentence and behaviour must not come back.
        self.assertNotIn("waits for the next window", HOST)


class TheGrammarsRefusals(unittest.TestCase):
    """Four forms, and a refusal a person can act on."""

    def test_the_generic_refusal_names_all_four_forms(self) -> None:
        sentence = block(SCHEDULE, "fn sentence() -> String {", "pub fn is_once")
        self.assertTrue(sentence, "the grammar's sentence is gone")
        for form in ("every 15 minutes", "daily at 09:00", "0 9 * * *",
                     "2026-12-01T09:00:00"):
            with self.subTest(form=form):
                self.assertIn(form, sentence)
        # A sentence, not a JSON blob or a status code read aloud.
        self.assertNotIn("{", sentence)
        self.assertNotIn("422", sentence)

    def test_the_compact_spellings_the_form_builds_parse(self) -> None:
        # The Repeat picker builds `every 15m`; refusing it would refuse the form's own output.
        every = block(SCHEDULE, 'if let Some(rest) = lower.strip_prefix("every ") {',
                      'daily at ')
        self.assertIn('"m" | "min" | "mins" | "minute" | "minutes"', every)
        self.assertIn('"h" | "hr" | "hrs" | "hour" | "hours"', every)
        # `15m` with no space: digits then the unit, glued.
        self.assertIn("is_ascii_digit", every)

    def test_a_five_field_string_is_a_cron_attempt_even_when_it_is_wrong(self) -> None:
        self.assertIn("does not read as a five-field cron expression", SCHEDULE)
        self.assertIn("*/5", SCHEDULE)

    def test_a_named_zone_is_resolved_or_refused_by_name(self) -> None:
        # A named zone is read from the host's real TZif database, so its DST transitions are the
        # host's own; a name the database does not carry is refused *naming it*. Never a silent
        # UTC fallback.
        self.assertIn("fn parse_in(raw: Option<&str>, dir: Option<&Path>)", SCHEDULE)
        self.assertIn("struct TzTable", SCHEDULE)
        self.assertIn("timezone database", SCHEDULE)
        self.assertIn("is not one this host can serve yet", SCHEDULE)
        self.assertIn("Zone::Named(table) => table.offset_at(epoch)", SCHEDULE)
        # The host refuses an unresolved zone at load and schedules nothing for it.
        self.assertIn("let Ok(zone) = Zone::parse(routine.timezone.as_deref()) else {", HOST)
        self.assertIn('"zone_ok": zone_ok', HOST)
        self.assertIn('"zone_note": zone_note', HOST)

    def test_a_one_shot_in_the_past_is_refused_at_create(self) -> None:
        self.assertIn("that one-shot time has already passed", HOST)

    def test_only_a_prompt_can_be_scheduled(self) -> None:
        # A skill or a script with no prompt would fire and do nothing: refused in the same words
        # the engine proxy uses.
        self.assertIn("this host can only schedule a prompt", HOST)
        self.assertIn("a prompt is required", HOST)

    def test_a_routine_needs_a_bot_the_host_itself_runs(self) -> None:
        self.assertIn("runs on this host's harness yet", HOST)
        self.assertIn("binding::has_binding_file(&st.home, bot)", HOST)

    def test_the_grace_window_stops_one_window_firing_twice(self) -> None:
        # Every computation advances from `now + GRACE`, so a late evaluation cannot re-fire a
        # window it already fired.
        self.assertIn("const GRACE_SECS: i64 = 60;", SCHEDULE)
        self.assertIn("let due_from = now + GRACE_SECS;", SCHEDULE)

    def test_an_interval_has_a_floor_and_a_week_ceiling(self) -> None:
        self.assertIn("Some(s) if (60..=7 * 86_400).contains(&s)", SCHEDULE)

    def test_the_missed_window_rule_is_the_overdue_window(self) -> None:
        # The scheduler advances from `last_run_at`, so a window that passed while the host was
        # off is overdue — fired once on boot, recorded late.
        self.assertIn("let late = now - due > late_threshold();", HOST)
        self.assertIn("fn late_threshold() -> i64 {", HOST)
        # The roster write is the record: one run appended, bounded to the last twenty.
        self.assertIn("row.runs.push(run);", HOST)
        self.assertIn("row.runs.drain(..keep);", HOST)


class HostFirstPrecedence(unittest.TestCase):
    """The table says `host`; the fallback is two refusals, in one place."""

    def test_the_route_table_serves_routines_from_the_host(self) -> None:
        self.assertIn('case .routines: return "GET|POST /v1/routines"', HOST_ROUTE)
        self.assertIn('case .routines: return "GET|POST /v1/bots/{bot}/routines"', HOST_ROUTE)
        self.assertIn("var hostFallbackRoute: String? {", HOST_ROUTE)
        # No socket frame: the engine path is the bridge's per-bot proxy route over HTTP, so the
        # table declares no RPC for it (a declared frame nothing sends fails `test_engine_routes`).
        rpc = block(HOST_ROUTE, "var engineRPC: EngineRPC? {", "var engineRPCs: [EngineRPC] {")
        self.assertIn("case .routines: return nil", rpc)
        self.assertIn("default: return nil", block(
            HOST_ROUTE, "var hostFallbackRoute: String? {", "var engineRPC: EngineRPC?"))

    def test_the_predicate_exists_once(self) -> None:
        self.assertEqual(POINTER.count("static func isHostFirstFallback("), 1,
                         "the fallback rule must live in one place")

    def test_the_fallback_is_engine_only_and_404_and_nothing_else(self) -> None:
        predicate = block(POINTER, "static func isHostFirstFallback(_ error: Error) -> Bool {",
                          "/// `GET /v1/routines?bot=")
        self.assertTrue(predicate, "the fallback predicate is gone")
        self.assertIn("if error is EngineOnlyRefusal { return true }", predicate)
        self.assertIn("status == 404 { return true }", predicate)
        self.assertIn("return false", predicate)
        # A transport error is not a routing question: no other status is named as a fallback.
        self.assertEqual(predicate.count("return true"), 2, predicate)

    def test_every_verb_asks_the_host_first_and_falls_back_only_there(self) -> None:
        bodies = {
            "list": ("public func routinesOnHost(", "/// `POST /v1/routines`"),
            "create": ("public func createRoutineOnHost(", "/// Pause or resume on the host's store"),
            "pause": ("public func setRoutinePausedOnHost(", "/// `DELETE /v1/routines/{id}`"),
            "delete": ("public func deleteRoutine(_ profile: String, id: String)",
                       "/// `POST /v1/routines/{id}/run`"),
        }
        for verb, (start, end) in bodies.items():
            with self.subTest(verb=verb):
                body = block(POINTER, start, end)
                self.assertTrue(body, f"the {verb} call is gone")
                self.assertIn("guard Self.isHostFirstFallback(error) else { throw error }", body)
        self.assertEqual(POINTER.count("guard Self.isHostFirstFallback(error) else { throw error }"),
                         4, "one guard per fallible verb")

    def test_run_now_has_no_engine_fallback(self) -> None:
        # Engine cron has no run-now, so there is nothing to fall back to: the host answers, or
        # the person gets the host's sentence.
        run = block(POINTER, "public func runRoutine(_ profile: String, id: String) async throws {",
                    "// MARK: Routines on the engine's cron")
        self.assertTrue(run, "the run-now call is gone")
        self.assertIn('v1/routines/\\(job)/run', run)
        self.assertNotIn("isHostFirstFallback", run)

    def test_the_app_asks_the_table_before_it_asks_a_route(self) -> None:
        self.assertIn("public func usesHostRoutines(", MODEL)
        self.assertIn("if case .host = path(for: .routines, bot: bot ?? selectedBotID)", MODEL)
        routines = block(MODEL, "public func routines(for profile: String) async throws -> [BotRoutine] {",
                         "/// Create a routine from the New Routine form")
        self.assertIn("if usesHostRoutines(profile) {", routines)
        self.assertIn("return try await client.routinesOnHost(profile)", routines)
        # The engine path is still there, and is the *else*.
        self.assertIn("return try await client.routines(profile)", routines)

    def test_the_engine_path_is_unchanged_for_an_engine_bot(self) -> None:
        self.assertIn("public func routines(_ profile: String) async throws -> [BotRoutine] {",
                      POINTER)
        self.assertIn('bridgeGET("v1/bots/\\(name)/routines", timeout: 20)', POINTER)


class BothSheetsOfferTheSameVerbs(unittest.TestCase):
    """The ＋, run-now and delete are on the phone's sheet and the Mac's panel."""

    def test_the_plus_is_on_both_sheets(self) -> None:
        phone = block(PHONE, "ToolbarItem(placement: .confirmationAction)",
                      "ToolbarItem(placement: .cancellationAction)")
        self.assertTrue(phone, "the phone sheet's toolbar is gone")
        self.assertIn("if let create, engineReason == nil {", PHONE)
        self.assertIn('Image(systemName: "plus")', phone)
        self.assertIn('accessibilityIdentifier("routines.add")', phone)
        mac = block(MAC, "private var header: some View {", "private var empty: some View {")
        self.assertTrue(mac, "the Mac panel's header is gone")
        self.assertIn("if engineReason == nil {", mac)
        self.assertIn('Image(systemName: "plus")', mac)
        self.assertIn('accessibilityIdentifier("routines.add")', mac)
        # Done is never inside the ＋ conditional: a collapsed toolbar took Done with it before,
        # and an unclosed conditional is how the Mac panel lost its Done (and would not compile).
        self.assertNotIn('Button("Done")', balanced(mac, "if engineReason == nil {"))
        self.assertNotIn('Button("Done")', balanced(PHONE, "if let create, engineReason == nil {"))
        # Both toolbars still draw Done, and the Mac panel still has its Reload beside it.
        self.assertIn('Button("Done") { dismiss() }', mac)

    def test_run_now_and_delete_are_row_actions_on_both(self) -> None:
        for name, source in (("phone", PHONE), ("mac", MAC)):
            with self.subTest(sheet=name):
                self.assertIn('accessibilityIdentifier("routines.runNow")', source)
                self.assertIn('accessibilityIdentifier("routines.delete")', source)
                self.assertIn('accessibilityIdentifier("routines.deleteConfirm")', source)
                self.assertIn("confirmationDialog(", source)
                # A run-now is hidden for a finished one-shot: there is no window left to fire.
                self.assertIn("if let runNow, !routine.completed {", source)

    def test_the_delete_is_behind_a_confirm_and_the_row_leaves_on_success(self) -> None:
        for name, source, anchor in (
            ("phone", PHONE, "private func confirmDelete(_ routine: BotRoutine) async {"),
            ("mac", MAC, "private func confirmDelete(_ routine: BotRoutine) async {"),
        ):
            with self.subTest(sheet=name):
                confirm = block(source, anchor, "deletingJobID = nil")
                self.assertTrue(confirm, f"{name}: the confirm's delete is gone")
                self.assertIn("try await delete(routine.id)", confirm)
                self.assertIn("await reload()", confirm)
                # A refusal keeps the row: the failure is the host's sentence, not a removal.
                self.assertIn("failure = error.localizedDescription", confirm)

    def test_the_shells_wire_the_two_new_verbs_to_the_model(self) -> None:
        for name, shell in (("phone", PHONE_SHELL), ("mac", MAC_SHELL)):
            with self.subTest(shell=name):
                self.assertIn("runNow: { id in try await", shell)
                self.assertIn("delete: { id in try await", shell)
        self.assertIn("public func runRoutineNow(_ id: String, for profile: String) async throws {",
                      MODEL)
        self.assertIn("public func deleteRoutine(_ id: String, for profile: String) async throws {",
                      MODEL)
        self.assertIn("try await client.runRoutine(profile, id: id)", MODEL)

    def test_the_mac_panel_no_longer_prints_the_refusal_wrapper(self) -> None:
        # `the host refused the turn (503)` is what a generic failure prints; the panel must catch
        # the engine-only refusal and draw its sentence as content instead.
        self.assertNotIn("the host refused the turn", MAC)
        self.assertIn("catch let refusal as EngineOnlyRefusal {", MAC)
        self.assertIn("engineReason = refusal.sentence", MAC)
        self.assertIn("failure = nil", MAC)
        # And the ＋ goes with it: there is no store on a host that cannot serve routines.
        self.assertIn("if engineReason == nil {", MAC)

    def test_the_phone_sheet_keeps_its_sentence_and_loses_the_plus(self) -> None:
        self.assertIn("if let refusal = error as? EngineOnlyRefusal {", PHONE)
        self.assertIn("engineReason = refusal.sentence", PHONE)
        self.assertIn('accessibilityIdentifier("routines.engineOnly")', PHONE)


class ARoutineTurnIsHeadless(unittest.TestCase):
    """Nobody is watching a scheduled turn, so nothing may wait for an owner."""

    def test_the_routine_fire_is_marked_headless_and_attaches_no_owner(self) -> None:
        fire = block(HOST_TURN, "pub(crate) async fn fire_routine_turn(", "pub(crate) struct RoutineFire")
        self.assertTrue(fire, "the routine fire is gone")
        self.assertIn("headless: true", fire)
        # An attached owner stream is what made the harness bridge an approval request to an app
        # that was not there: the turn waited out its whole ceiling and recorded a timeout.
        self.assertNotIn("attach_owner_stream", fire)

    def test_a_headless_turn_passes_the_harness_no_owner(self) -> None:
        self.assertIn("owner: (!input.headless).then(|| Arc::clone(&input.owner))", HOST_TURN)
        # A person's send is not headless: the app answers that turn's cards.
        send = block(HOST_TURN, "let Some(claimed) = hub().claim(&bot, &turn_id, steerable",
                     "Ok(Json(json!({")
        self.assertIn("headless: false", send)
        self.assertIn("attach_owner_stream(&claimed.owner, &bot)", send)

    def test_the_harness_answers_when_no_approver_is_attached(self) -> None:
        harness = code(read("duned/src/harness/mod.rs"))
        self.assertIn("let owner = ctx.owner.clone().unwrap_or_else(owner::OwnerHub::new);", harness)
        self.assertIn(".is_attached()", harness)
        self.assertIn("request.default_option()", harness)


class TheDocsAgree(unittest.TestCase):
    """The matrix row and the two documents must say what the code does."""

    def test_the_matrix_row_says_host_and_names_the_new_verbs(self) -> None:
        rows = [line for line in MATRIX.splitlines()
                if line.startswith("| Routines: see, create, pause, resume")]
        self.assertEqual(len(rows), 1, "the routines row is gone from the matrix")
        row = rows[0]
        self.assertIn("| host —", row)
        self.assertNotIn("engineOnly", row)
        for route in ("/v1/routines", "/v1/routines/{id}", "/v1/routines/{id}/run"):
            with self.subTest(route=route):
                self.assertIn(route, row)
        # Delete is an app surface now, not a route with no client verb.
        delete_rows = [line for line in MATRIX.splitlines()
                       if line.startswith("| Delete a routine |")]
        self.assertEqual(len(delete_rows), 1)
        self.assertIn("DELETE /v1/routines/{id}", delete_rows[0])
        self.assertIn("| host —", delete_rows[0])

    def test_the_apps_doc_has_the_section_the_owner_reads(self) -> None:
        self.assertIn("## Routines: the host runs them itself", APPS)
        for phrase in ("**The ＋**", "**Run now**", "**Delete**", "0600", "late: true",
                       "every 15 minutes", "daily at 09:00", "0 9 * * *",
                       "2026-12-01T09:00:00", "What runs when the host was off"):
            with self.subTest(phrase=phrase):
                self.assertIn(phrase, APPS)

    def test_the_changelog_entry_is_the_new_truth(self) -> None:
        entry = block(CHANGELOG, "- **Routines are the host's own now", "- **Settings → Bots:")
        self.assertTrue(entry, "the changelog entry is gone")
        self.assertIn("routines.json", entry)
        self.assertIn("run", entry)
        self.assertNotIn("stays `engineOnly`", CHANGELOG)


if __name__ == "__main__":
    unittest.main()
