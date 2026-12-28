"""The harness version board, drawn on both shells.

The host has had the routes for a while — `GET /v1/harness` answers one row per driver with the
version its binary printed and the pin the image was built with, and `POST
/v1/harness/{driver}/update` answers a job that is polled. The apps did not draw any of it, so the
owner's Settings showed a harness list with no version and no way to move one forward.

These guards are about the wiring a compiler cannot check and this box cannot run (there is no Swift
toolchain here): the client names all three routes, the panes draw the marker and gate the button on
the host's own `updatable`, a refusal is printed as the host's sentence, and neither shell invents a
version it did not read. The behavioural half of the board lives in Rust
(`duned/src/harness/update.rs`, guarded by `Tests/test_harness_versions_and_updates.py`).
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

VALUES = (ROOT / "Sources" / "DuneKit" / "HarnessUpdate.swift").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")

MAC_PANE = (ROOT / "Apps" / "DuneMac" / "Views" / "ProvidersSettingsTab.swift").read_text(
    encoding="utf-8")
MAC_SETTINGS = (ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift").read_text(
    encoding="utf-8")
PHONE_PANE = (ROOT / "Apps" / "DuneMobile" / "Views" / "ProviderLoginsScreen.swift").read_text(
    encoding="utf-8")
PHONE_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(
    encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone.

    Empty rather than raising, so a removed guard fails the check that names it rather than the
    import of the whole file.
    """
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class TheClientNamesTheThreeRoutes(unittest.TestCase):
    def test_the_urls_are_the_hosts_three_routes(self) -> None:
        board = block(CLIENT, "public static func harnessBoardURL", "public static func harnessUpdateURL")
        self.assertIn('appendingPathComponent("v1")', board)
        self.assertIn('appendingPathComponent("harness")', board)

        update = block(CLIENT, "public static func harnessUpdateURL", "public static func harnessUpdateJobURL")
        self.assertIn("harnessBoardURL(base: base)", update)
        self.assertIn('appendingPathComponent("update")', update)

        # The job route is the update route plus the id the host answered with.
        job = block(CLIENT, "public static func harnessUpdateJobURL", "// MARK: Attachments")
        self.assertIn("harnessUpdateURL(driver: driver, base: base)", job)
        self.assertIn("appendingPathComponent(job)", job)

    def test_the_three_calls_exist_and_carry_the_bearer_path(self) -> None:
        self.assertIn("public func harnessBoard() async throws -> [HostHarness]?", CLIENT)
        self.assertIn("public func startHarnessUpdate(driver: String) async throws -> HarnessUpdateJob",
                      CLIENT)
        self.assertIn("public func harnessUpdateJob(driver: String, job: String) async throws -> HarnessUpdateJob",
                      CLIENT)
        # Every call goes through `perform`, which is where `HostCredential` attaches the bearer.
        for name in ("harnessBoard", "startHarnessUpdate", "harnessUpdateJob"):
            body = block(CLIENT, f"public func {name}(", "\n    }")
            self.assertIn("try await perform(request, via: endpoint)", body, name)

    def test_an_older_host_answers_nil_or_a_sentence_never_a_crash(self) -> None:
        board = block(CLIENT, "public func harnessBoard()", "public func startHarnessUpdate")
        self.assertIn("case 404, 405:", board)
        self.assertIn("return nil", board)
        # A press on a host with no such route is one sentence, not a crash and not a code.
        start = block(CLIENT, "public func startHarnessUpdate(", "public func harnessUpdateJob")
        self.assertIn("BotEventsError.harnessesUnavailable", start)
        # A poll of a job id this host gave us is a different 404: the job is gone (the host
        # restarted mid-install), and its own sentence is what the row prints.
        job = block(CLIENT, "public func harnessUpdateJob(", "\n    }")
        self.assertIn("BotEventsError.hostRefused(", job)
        self.assertIn("case harnessesUnavailable", CLIENT)
        self.assertIn("this host does not report harness versions yet", CLIENT)

    def test_a_job_is_the_wrapped_shape_both_routes_answer(self) -> None:
        # `{"job": …}` from `update::start_route` and `update::job_route`; a body without it is
        # malformed, not a job this app made up.
        self.assertIn('object["job"] as? [String: Any]', CLIENT)
        self.assertIn("public let warmClosed: Int", VALUES)
        self.assertIn('object["warm_closed"]', VALUES)


class TheBoardIsPublishedAndCheapToRead(unittest.TestCase):
    def test_the_model_publishes_the_board_and_its_one_update_state(self) -> None:
        self.assertIn("@Published public private(set) var harnessBoard: [HostHarness] = []", MODEL)
        self.assertIn("@Published public private(set) var harnessUpdates: [String: HarnessUpdateState]",
                      MODEL)
        self.assertIn("public func refreshHarnesses() async", MODEL)
        # One read at a time per host generation: a second call for the same host is dropped,
        # while a switched host starts its own board read instead of being blocked by the old one.
        refresh = block(MODEL, "public func refreshHarnesses() async {", "/// What one driver's row")
        self.assertIn("guard harnessBoardLoadingGeneration != generation else { return }", refresh)
        self.assertIn("guard generation == cacheGeneration, ObjectIdentifier(diskCache) == store else { return }", refresh)

    def test_a_failed_read_leaves_no_numbers(self) -> None:
        refresh = block(MODEL, "public func refreshHarnesses() async {", "/// What one driver's row")
        # Both failure arms clear the board before setting the sentence — a stale version under a
        # fresh heading is a claim the app cannot make.
        self.assertIn("harnessBoard = []", refresh)
        self.assertIn("harnessBoardError = error.localizedDescription", refresh)
        self.assertIn("harnessBoardError = BotEventsError.harnessesUnavailable.message", refresh)

    def test_the_job_is_polled_and_stops(self) -> None:
        poll = block(MODEL, "private func runHarnessPoll(", "/// The install finished")
        self.assertIn("while !Task.isCancelled", poll)
        self.assertIn("try await readHarnessJob(driver: driver, job: job.id)", poll)
        self.assertIn("Task.sleep(nanoseconds: Self.harnessPollInterval)", poll)
        # Ends on done, on failure and on its own deadline — never on a guess.
        self.assertIn("case .some(.done):", poll)
        self.assertIn("case .some(.failed):", poll)
        self.assertIn("harnessUpdateDeadline", poll)
        self.assertIn("public func stopHarnessUpdatePolls()", MODEL)


class ThePanesDrawTheVersionAndOneVerb(unittest.TestCase):
    def test_both_panes_mark_an_available_update_beside_the_built_version(self) -> None:
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn('Text("Update available")', source, name)
            self.assertIn('Text("Up to date")', source, name)
            # Only the current runtime version is printed; the image's baked pin is not shown.
            self.assertNotIn('image \\(built)', source, name)

    def test_the_update_button_is_drawn_only_where_the_host_says_updatable(self) -> None:
        mac = block(MAC_PANE, "private var draws: Bool", "\n    }")
        self.assertIn("harness.hasUpdate && harness.updatable", mac)
        phone = block(PHONE_PANE, "private func actionLine(", "if driver.login.isPending {")
        self.assertIn("harness.hasUpdate, harness.updatable", phone)
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn('"Update"', source, name)
            self.assertIn("model.startHarnessUpdate(driver", source, name)

    def test_a_driver_that_cannot_be_updated_says_why_in_one_sentence(self) -> None:
        # The sentence is the host's own copy (`update::not_updatable`), carried to the panes as
        # `note` so the reason a button is missing and the reason a press would be refused cannot
        # drift — and so the image tag only the host knows appears in it.
        self.assertIn("public var notUpdatableSentence: String? {", VALUES)
        self.assertIn("comes with this image rather than from npm", VALUES)
        self.assertIn("installs npm packages, so a newer image is how it moves forward", VALUES)
        self.assertNotIn("not installed from npm on this host", VALUES)
        self.assertIn("public let note: String?", VALUES)
        self.assertIn('row["note"] as? String', VALUES)
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn("harness.hasUpdate, let sentence = harness.notUpdatableSentence", source, name)

    def test_the_version_is_printed_once_from_the_normalised_number(self) -> None:
        # `v{versionNumber}`, decoded from the host, is the one version line. The raw `--version`
        # line is never prefixed with `v`, and the Mac row's detail line no longer repeats it.
        self.assertIn("public let versionNumber: String?", VALUES)
        self.assertIn('row["version_number"] as? String', VALUES)
        self.assertIn(r'if let versionNumber { return "v\(versionNumber)" }', VALUES)
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn("harness.installedVersion", source, name)
            self.assertNotIn('harness.version.map { "v\\($0)" }', source, name)
        detail = block(MAC_PANE, "private func detailLine(", "\n    }")
        self.assertNotIn("driver.version", detail, "the row printed the version twice")
        self.assertIn("driver.transport", detail)

    def test_the_row_span_is_the_installed_number_and_the_image_pin_and_no_arrow(self) -> None:
        # The vendor's newest version used to be appended here as `→ <upstream>` and the line
        # truncated to `image 2.4.3 → 2.4…` on the row. The row is one line at a narrow width, so it
        # carries the two numbers it exists for; the client still decodes `upstream_version` (the
        # board's third fact) and the job's finished line keeps `from → to`.
        self.assertIn("public let upstreamVersion: String?", VALUES)
        self.assertIn('row["upstream_version"] as? String', VALUES)
        self.assertIn("upstreamVersion != builtVersion", VALUES)
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertNotIn("harness.newerUpstream", source, name)
            line = block(source, "private func versionLine(", "\n    }")
            self.assertIn("harness.installedVersion", line, name)
            self.assertNotIn("built", line, f"{name} shows the baked image pin instead of the current version")
            self.assertNotIn("image ", line, name)
            self.assertNotIn("→", line, f"{name} puts the vendor's number back on the row")

    def test_a_null_update_answer_is_unknown_and_never_up_to_date(self) -> None:
        self.assertIn("public var isUpToDate: Bool { updateAvailable == false }", VALUES)
        self.assertIn("public var hasUpdate: Bool { updateAvailable == true }", VALUES)
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn("No image version to compare against", source, name)

    def test_a_harness_the_board_does_not_list_draws_nothing(self) -> None:
        self.assertIn("if let harness = boardRow {", MAC_PANE)
        self.assertIn("if let harness = harnessRow(driver) {", PHONE_PANE)

    def test_a_board_that_could_not_be_read_is_one_line_and_no_numbers(self) -> None:
        # `harnessBoardError` is set on every failed read and the board is cleared with it, so the
        # pane has nothing to draw a number from — and says why instead.
        self.assertIn("harnessBoardError: String?", MODEL)
        self.assertIn("if let sentence = model.harnessBoardError {", MAC_PANE)
        self.assertIn("Text(sentence)", block(MAC_PANE, "private struct HarnessBoardNote", "\n}"))
        self.assertIn("if let boardError = model.harnessBoardError {", PHONE_PANE)
        self.assertIn("Text(boardError)", block(PHONE_PANE, "if let boardError", "\n            }"))
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            self.assertIn("harnessBoardFailure", source, name)


class TheRefusalIsTheHostsSentence(unittest.TestCase):
    def test_the_model_keeps_the_sentence_verbatim(self) -> None:
        start = block(MODEL, "public func startHarnessUpdate(", "/// Stop asking about running jobs")
        self.assertIn("harnessUpdates[name] = .refused(error.localizedDescription)", start)
        # And the client puts the route's own `detail` into that error rather than a code.
        self.assertIn("BotEventsError.hostRefused(status: http.statusCode", CLIENT)
        self.assertIn('Self.detail(from: data) ?? ""', CLIENT)

    def test_both_panes_print_it_and_never_a_code(self) -> None:
        for name, source in (("ProvidersSettingsTab", MAC_PANE), ("ProviderLoginsScreen", PHONE_PANE)):
            refused = block(source, "case .refused(let sentence):", "}")
            self.assertIn("Text(sentence)", refused, name)
            # Nothing in the refusal arm composes a status word of its own.
            self.assertNotIn("statusCode", refused, name)
            self.assertNotIn("(\\(status))", refused, name)


class TheFinishedRowSaysWhatMoved(unittest.TestCase):
    def test_from_to_and_the_warm_sessions(self) -> None:
        self.assertIn("case done(from: String?, to: String?, closedWarmSessions: Int)", VALUES)
        finished = block(VALUES, "public var finishedSentence: String?", "\n    }")
        self.assertIn("→", finished)
        self.assertIn("warmed", finished)
        self.assertIn("session was", VALUES)


class SettingsLoadsItOnBothShells(unittest.TestCase):
    def test_the_mac_settings_window_reads_the_board_on_arrival(self) -> None:
        self.assertIn(".task { await store.model.refreshHarnesses() }", MAC_SETTINGS)

    def test_the_mac_sidebar_says_how_many_are_waiting(self) -> None:
        self.assertIn("HarnessUpdateBadge(model: store.model)", MAC_SETTINGS)
        self.assertIn("harnessBoard.filter(\\.hasUpdate).count", MAC_SETTINGS)

    def test_the_phone_settings_reads_the_board_on_arrival(self) -> None:
        # The root is now an index: opening Agent runtime sign-ins is the arrival that loads the board.
        self.assertIn("ProviderLoginsScreen(model: model)", PHONE_SETTINGS)
        self.assertIn(".task { await model.refreshHarnesses() }", PHONE_PANE)
        self.assertIn("harnessBoard.filter(\\.hasUpdate).count", PHONE_SETTINGS)

    def test_both_panes_refresh_and_stop_polling_when_they_go_away(self) -> None:
        for name, source, model in (("ProvidersSettingsTab", MAC_PANE, "store.model"),
                                    ("ProviderLoginsScreen", PHONE_PANE, "model")):
            self.assertIn(f"await {model}.refreshHarnesses()", source, name)
            self.assertIn(f"onDisappear {{ {model}.stopHarnessUpdatePolls() }}", source, name)


if __name__ == "__main__":
    unittest.main()
