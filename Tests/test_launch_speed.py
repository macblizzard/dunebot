"""Guards for what the launch gate waits for: the splash lifts on the roster and the selected
bot's session, not after a chain of enrichment reads each crossed the wire in turn."""
import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent
MODEL = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text(encoding="utf-8")


def function(source: str, marker: str) -> str:
    start = source.index(marker)
    opened = source.index("{", start)
    depth = 0
    for offset, char in enumerate(source[opened:], start=opened):
        if char == "{":
            depth += 1
        elif char == "}":
            depth -= 1
            if depth == 0:
                return source[opened + 1:offset]
    raise AssertionError(marker)


class TheSplashDoesNotWaitForEnrichment(unittest.TestCase):

    def test_the_session_comes_right_after_the_roster(self) -> None:
        start = function(MODEL, "private func performStart() async {")
        self.assertLess(start.index("await loadBots()"), start.index("await loadSessions()"))
        self.assertLess(start.index("await loadSessions()"), start.index("startUnreadSweep()"))
        for later in ("loadBotCategories()", "loadModelLabel()", "checkHostUpdate()"):
            self.assertGreater(start.index(later), start.index("startUnreadSweep()"), later)

    def test_the_three_enrichment_reads_run_in_parallel(self) -> None:
        start = function(MODEL, "private func performStart() async {")
        self.assertIn("async let categories: Void = loadBotCategories()", start)
        self.assertIn("async let modelLabel: Void = loadModelLabel()", start)
        self.assertIn("async let hostUpdate: Void = checkHostUpdate()", start)
        self.assertIn("_ = await (categories, modelLabel, hostUpdate)", start)

    def test_the_roster_is_read_once_at_launch(self) -> None:
        start = function(MODEL, "private func performStart() async {")
        self.assertNotIn("loadHarnessRoster()", start)
        load = function(MODEL, "public func loadBots() async {")
        self.assertIn("let roster = await readHarnessRoster()", load)

    def test_previews_fill_in_behind_the_list_not_in_front_of_it(self) -> None:
        load = function(MODEL, "public func loadBots() async {")
        self.assertNotIn("await loadBotPreviews()", load,
                         "the preview sweep must not hold the roster's answer")
        self.assertIn("Task { [weak self] in await self?.loadBotPreviews() }", load)

    def test_the_splash_gate_waits_only_for_roster_and_session(self) -> None:
        gate = (ROOT / "Sources/DuneAppKit/LaunchGateView.swift").read_text(encoding="utf-8")
        for signal in ("isConnected: connection.isLive", "rosterAnswered: rosterAnswered",
                       "sessionsAnswered: sessionsAnswered"):
            self.assertIn(signal, gate)
        self.assertNotIn("modelLabel", gate)
        self.assertNotIn("hostUpdate", gate)


if __name__ == "__main__":
    unittest.main()


class ATokenMintNeverFreezesTheOpen(unittest.TestCase):
    """The 20-second Opening… was a dead socket on the five-minute token mint: every request
    queued behind one unstoppable `POST /v1/token`."""

    def test_the_mint_bounds_each_attempt_and_retries(self) -> None:
        cred = (ROOT / "Sources/DuneKit/HostCredential.swift").read_text(encoding="utf-8")
        self.assertIn("public static let mintTimeout: TimeInterval = 5", cred)
        self.assertIn("public static let mintAttempts = 2", cred)
        self.assertIn("request.timeoutInterval = Self.mintTimeout", cred)
        self.assertIn("for attempt in 0..<Self.mintAttempts {", cred)
        self.assertIn("try? await Task.sleep(nanoseconds: 250_000_000)", cred)

    def test_the_foreground_mints_the_token_before_a_tap_can_need_it(self) -> None:
        env = (ROOT / "Apps/DuneMobile/App/AppEnvironment.swift").read_text(encoding="utf-8")
        self.assertIn("func warmCredential() async {", env)
        self.assertIn("_ = try? await credential.bearer()", env)
        app = (ROOT / "Apps/DuneMobile/DuneMobileApp.swift").read_text(encoding="utf-8")
        self.assertIn("Task { await app.warmCredential() }", app)
