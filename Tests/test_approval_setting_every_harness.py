"""The host's approval mode is one setting that every harness obeys.

The owner's report (2026-12-03): "when we set a approval mode, like ask always or always approve,
it should take effect on all our harnesses, it should be wired like that" — and the pane read
"applies to 0 on this host", which made no sense. Two properties of the wiring are pinned here,
the same way the other app guards work (Swift does not build on this host):

* the mode is read host-wide by the turn path, before any card is emitted, and the answer is an
  option the agent's own request advertised — never a token this host guessed;
* the pane's count is the host's whole roster, and its sentence says what it counts.
"""

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
DAEMON = ROOT / "duned" / "src"

MAC = ROOT / "Apps/DuneMac/Views/ApprovalSettingsTab.swift"
IOS = ROOT / "Apps/DuneMobile/Views/SettingsScreen.swift"
KIT = ROOT / "Sources/DuneKit/ApprovalSettings.swift"
HARNESS = DAEMON / "harness" / "mod.rs"
ACP = DAEMON / "harness" / "acp.rs"
BRIDGE = DAEMON / "bridge_routes.rs"
TURN = DAEMON / "harness_turn.rs"
WEB_TURN = DAEMON / "web" / "turn.rs"
FIXTURE = ROOT / "duned" / "tests" / "fixtures" / "fake_acp.pl"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheModeIsReadHostWide(unittest.TestCase):
    def test_every_turn_reads_the_saved_mode_from_the_store(self) -> None:
        turn = read(TURN)
        self.assertIn("auto_approve: crate::bridge_routes::auto_approve(&st.store)", turn)
        web = read(WEB_TURN)
        self.assertIn("auto_approve: crate::bridge_routes::auto_approve(&registry.app.store)", web)
        # Both surfaces read the same one document; neither keeps a second copy of the policy.
        for source in (turn, web):
            self.assertIn("bridge_routes::auto_approve", source)

    def test_auto_approve_answers_before_a_card_is_emitted(self) -> None:
        harness = read(HARNESS)
        # The decision is taken in the permission arm, in a branch ahead of the `approver` arm that
        # emits `approval_request` — so an answered request never shows the owner a card.
        self.assertIn("if ctx.auto_approve {", harness)
        auto_branch = harness.split("if ctx.auto_approve {", 1)[1]
        auto_branch = auto_branch.split("// With a UI attached the request is the UI's to answer", 1)[0]
        self.assertIn("request.always_option()", auto_branch)
        self.assertIn('"decidedBy"', auto_branch)
        self.assertNotIn("approval_request", auto_branch)

    def test_the_answer_is_an_option_the_request_advertised(self) -> None:
        # `always_option` reads the request's own options: allow_always, then allow_once, then any
        # allow. There is no third spelling anywhere that maps a host token onto a driver's id.
        acp = read(ACP)
        self.assertIn("pub fn always_option(&self) -> Option<&PermissionOption>", acp)
        self.assertIn('o.kind == "allow_always"', acp)
        self.assertIn('o.kind == "allow_once"', acp)

    def test_a_request_with_no_allow_option_is_asked_not_invented(self) -> None:
        harness = read(HARNESS)
        self.assertIn("offered no allow", harness)
        self.assertIn("asking the owner instead of inventing consent", harness)


class EveryDriverObeyTheOneSetting(unittest.TestCase):
    def test_no_driver_is_special_cased_in_the_turn_path(self) -> None:
        # The mode is not gated by a capability flag or a driver id: the turn answers whatever
        # permission request arrives, on whichever harness asked.
        for source in (read(HARNESS), read(TURN), read(WEB_TURN), read(BRIDGE)):
            for driver in ("opencode", "omp", "codex", "dsh"):
                self.assertNotIn(f'"{driver}" == ', source)
                self.assertNotIn(f'"{driver}" => ', source)

    def test_the_capability_table_matches_what_the_harnesses_do(self) -> None:
        drivers = read(DAEMON / "harness" / "drivers.rs")
        for driver in ("opencode", "omp", "codex", "dsh"):
            entry = drivers.split(f'pub const {driver.upper()}: Driver', 1)[1]
            entry = entry.split("///", 1)[0]
            self.assertIn("permission_requests: true", entry)


class ThePaneCountsTheWholeRoster(unittest.TestCase):
    def test_the_count_is_the_bots_field_not_the_saved_rows(self) -> None:
        kit = read(KIT)
        self.assertIn("public let bots: Int?", kit)
        self.assertIn("public var coveredBots: Int { bots ?? profiles.count }", kit)
        for name, view in (("mac", MAC), ("ios", IOS)):
            source = read(view)
            self.assertIn("settings.coveredBots" if name == "mac" else "approvalSettings.coveredBots", source)
            self.assertNotIn(".profiles.count) bots on this host", source)

    def test_the_sentence_says_what_it_counts(self) -> None:
        for view in (MAC, IOS):
            source = read(view)
            self.assertIn('"Applies to all \\(bots) bots on this host."', source)
            self.assertIn("No approval mode is saved yet", source)
            # The old sentence could read 0 because it counted rows that were never written.
            self.assertNotIn("different approval modes", source)
            self.assertNotIn("different modes", source)
            self.assertNotIn("Applies to 0", source)

    def test_no_driver_id_is_named_in_either_pane(self) -> None:
        for view in (MAC, IOS):
            source = read(view)
            for driver in ("opencode", "omp", "codex", "dsh"):
                self.assertNotIn(f'"{driver}"', source)


class TheHostServesTheTruth(unittest.TestCase):
    def test_the_view_counts_the_union_of_bots(self) -> None:
        bridge = read(BRIDGE)
        self.assertIn("fn host_bots(", bridge)
        self.assertIn('home.join("bots")', bridge)
        self.assertNotIn('engine_home.join("profiles")', bridge)
        self.assertIn('"bots": bots.len()', bridge)

    def test_the_saved_mode_is_the_only_source(self) -> None:
        bridge = read(BRIDGE)
        self.assertIn("pub(crate) fn auto_approve(store: &Store) -> bool", bridge)
        self.assertIn('== Some("off")', bridge)
        # Only the three spellings are honoured; another value is treated as unset, which asks.
        self.assertIn('const APPROVAL_MODES: [&str; 3] = ["manual", "smart", "off"]', bridge)

    def test_the_fixture_writes_the_dialects_the_owner_saw(self) -> None:
        fixture = read(FIXTURE)
        for dialect, ids in (
            ("omp", ("allow-once", "allow-always")),
            ("dsh", ("approve", "approve-always")),
        ):
            self.assertIn(dialect, fixture)
            for option_id in ids:
                self.assertIn(option_id, fixture)


class TheRustSuiteProvesTheBehaviour(unittest.TestCase):
    """The stub ACP child covers omp and dsh end to end; these source checks keep the tests there."""

    def test_the_integration_tests_drive_omp_and_dsh(self) -> None:
        tests = read(ROOT / "duned" / "tests" / "harness_turn.rs")
        self.assertIn("fn allow_always_answers_the_permission_request_itself_on_every_harness", tests)
        self.assertIn('("omp", "omp", "allow-always")', tests)
        self.assertIn('("dsh", "dsh", "approve-always")', tests)
        self.assertIn("fn a_mode_of_ask_still_raises_the_card_on_the_harness", tests)
        self.assertIn("fn a_request_with_no_allow_option_falls_back_to_asking_the_owner", tests)


if __name__ == "__main__":
    unittest.main()
