from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


def between(text: str, start: str, end: str) -> str:
    i = text.index(start)
    j = text.index(end, i + len(start))
    return text[i:j]


MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
LEDGER = read("Sources", "DuneAppKit", "LiveTurnLedger.swift")
COORD = read("Apps", "DuneMobile", "Views", "LiveActivityCoordinator.swift")
IOS_LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
INBOX = read("Sources", "DuneUI", "WaitingBotsInbox.swift")
CACHE = read("Sources", "DuneKit", "CacheStore.swift")


class N01BottomBell(unittest.TestCase):
    def test_bottom_pill_is_usage_more_settings_notifications(self) -> None:
        pill = between(IOS_LIST, "private var bottomPill: some View {", "private var updateNeedsAttention")
        order = [pill.index("botList.usage"), pill.index("botList.more"),
                 pill.index("botList.settings"), pill.index("notificationsPillButton")]
        self.assertEqual(order, sorted(order))
        self.assertIn(".duneGlass(Capsule(), interactive: true)", pill)
        toolbar = between(IOS_LIST, "ToolbarItemGroup(placement: .topBarTrailing)", "// A plus, because")
        self.assertNotIn("bell", toolbar)
        bell = between(IOS_LIST, "private var notificationsPillButton: some View {", "    // MARK: Toolbar")
        self.assertIn('accessibilityIdentifier("botList.notifications")', bell)
        self.assertIn("route = .waiting", bell)
        self.assertIn("Geometry.touchTarget", bell)

    def test_update_attention_is_distinct_from_unread_replies(self) -> None:
        self.assertIn("waitingDot(waitingChatCount > 0, size: 6)", IOS_LIST)
        self.assertIn("if waitingChatCount == 0 && updateNeedsAttention", IOS_LIST)
        self.assertIn("arrow.down.circle.fill", IOS_LIST)
        self.assertIn("Notifications, host update available", IOS_LIST)
        self.assertIn('Text(hostUpdate != nil ? "No unread replies." : "Nothing waiting.")', INBOX)


class N02UnreadConsistency(unittest.TestCase):
    def test_read_frontier_clears_every_mirror(self) -> None:
        mark = between(MODEL, "public func markRead(_ botID: String, at date: Date = Date()) {", "private var lastReadKey")
        self.assertLess(mark.index("if let existing = lastRead[botID], existing >= date { return }"),
                        mark.index("unreadBots.remove(botID)"),
                        "a stale read must not erase a newer unread event")
        for token in ("unreadBots.remove(botID)", "unreadCounts[botID] = nil",
                      "harnessUnread[botID] = nil"):
            self.assertIn(token, mark)
        all_read = between(MODEL, "public func markAllRead(at date: Date = Date()) {", "public func markUnread(")
        self.assertIn("harnessUnread[id] = nil", all_read)
        self.assertIn("pendingClearBots.insert(id)", all_read)
        self.assertIn("ids.formUnion(harnessUnread.keys)", all_read)
        self.assertIn("markRoomRead(room.id, seq: covered)", all_read)

    def test_stale_preview_answers_are_fenced_by_marks_and_generation(self) -> None:
        previews = between(MODEL, "private func readPreviews(force: Bool) async {", "/// Re-read the open conversation shortly")
        for token in ("let marksAtRequest = marks", "let changedMarks: Set<String> = Set(ids.filter",
                      "guard generation == cacheGeneration, diskCache === cache else { return }",
                      "let changedUnreadBots = changedMarks.union",
                      "for (bot, count) in feed.unread where ids.contains(bot) && !changedUnreadBots.contains(bot)",
                      "for (bot, count) in harnessUnread where ids.contains(bot)",
                      "&& !changedUnreadBots.contains(bot) && count > 0 && bot != visibleBotID",
                      "schedulePreviewsCatchUp()", "unreadBots = Set(applied.keys)"):
            self.assertIn(token, previews)
        apply = between(MODEL, "private func applyHarnessRoster(_ roster: [HarnessBot]) {", "/// Read the host's roster again")
        self.assertIn("isCoveredByReadFrontier(row.id, at: row.lastAt)", apply)
        self.assertIn("unreadCounts[row.id] = nil", apply)
        has = between(MODEL, "public var hasAnyUnread: Bool {", "public func markRead(")
        self.assertIn("unreadCounts.values.contains(where: { $0 > 0 })", has)
        self.assertIn("roomUnreadCounts.values.contains(where: { $0 > 0 })", has)

    def test_pending_approvals_are_not_touched_by_read_clearing(self) -> None:
        mark = between(MODEL, "public func markRead(_ botID: String, at date: Date = Date()) {", "private var lastReadKey")
        self.assertNotIn("pendingRequests", mark)
        all_read = between(MODEL, "public func markAllRead(at date: Date = Date()) {", "public func markUnread(")
        self.assertNotIn("pendingRequests", all_read)


class N03TerminalLiveActivity(unittest.TestCase):
    def test_model_emits_each_authoritative_terminal_outcome(self) -> None:
        self.assertIn("endLiveActivityTurn(.completed, replyText: finalText)", MODEL)
        self.assertIn("endLiveActivityTurn(.failed)", MODEL)
        self.assertIn("endLiveActivityTurn(.cancelled)", MODEL)
        self.assertIn("beginLiveActivityTurn()", between(MODEL, "private func beginLiveTurn() {", "Where this turn's rows begin"))
        self.assertIn("beginLiveActivityTurn(bot: bot, session: selectedSessionID", MODEL)
        reset = between(MODEL, "private func resetForBotSwitch() {", "The id-to-durable map")
        self.assertIn("liveTurnLedger.clearSilently()", reset)
        self.assertNotIn("endLiveActivityTurn", reset)

    def test_ledger_is_pure_and_testable(self) -> None:
        for token in ("public struct LiveTurnLedger", "public private(set) var active: LiveTurnActivity?",
                      "public mutating func begin(", "public mutating func end(id: UUID? = nil",
                      "public mutating func clearSilently()"):
            self.assertIn(token, LEDGER)
        swift_tests = read("Tests", "DuneAppKitTests", "LiveTurnLedgerTests.swift")
        for name in ("test_terminal_ends_once_and_duplicate_terminal_is_idempotent",
                     "test_stale_terminal_id_cannot_end_a_newer_turn",
                     "test_selection_clear_is_silent_without_a_fake_terminal"):
            self.assertIn(name, swift_tests)

    def test_coordinator_retains_terminal_cards_and_fences_stale_writes(self) -> None:
        sweep = between(COORD, "func retireLeftovers() {", "/// Serialise every ActivityKit mutation")
        self.assertIn("await leftover.end(content, dismissalPolicy: .default)", sweep)
        self.assertIn("phase != .done", sweep)
        finish = between(COORD, "private func finish(_ done: CompletedLiveTurn) {", "static var doneWords")
        self.assertIn("guard done.id == representedTurnID else { return }", finish)
        self.assertIn("let id = card.id", finish)
        self.assertIn("await card.end(content, dismissalPolicy: .default)", finish)
        self.assertIn("pendingTerminal = content", finish)
        push = between(COORD, "private func push(", "// MARK: Turn transitions")
        self.assertIn("guard self.representedTurnID == turn, self.activity?.id == id else { return }", push)
        self.assertIn("guard self.terminalTurnID != turn else { return }", push)
        self.assertIn("enqueue {", COORD)
        self.assertNotIn("abandonForSelectionChange", COORD)
        self.assertNotIn("dismissalPolicy: .immediate", COORD)
        self.assertNotIn("dismissalPolicy: .after", COORD)
        self.assertEqual(COORD.count("Activity.request("), 1)
        # No card writes on scene/background hooks; approval keeps the turn active.
        for forbidden in ("scenePhase", "didEnterBackground", "willResignActive"):
            self.assertNotIn(forbidden, COORD)
        self.assertIn("hasPendingRequests ? .needsYou : .working", COORD)

class R01QueueStaleFences(unittest.TestCase):
    def test_reconcile_and_failure_are_fenced_to_the_current_route(self) -> None:
        reconcile = between(MODEL, "private func reconcileQueue(after target:", "private func applyQueueReconcilePage")
        catch = reconcile.split("} catch {", 1)[1]
        self.assertIn("guard queueTargetIsViewing(target) else {", catch)
        self.assertIn("return .stale", catch)
        self.assertIn("let coversAll = page.cursor == nil || page.total <= page.rows.count", reconcile)
        self.assertIn("guard coversAll else { return .unknown }", reconcile)
        failure = between(MODEL, "private func handleQueueFailure(", "let status = Self.hostStatus(of: error)")
        self.assertIn("guard queueTargetIsViewing(target) else {", failure)
        self.assertIn("return", failure)
        publish = between(MODEL, "private func publishQueueOutcome(", "private func hostInstructions")
        self.assertIn("guard queueTargetIsViewing(target) else {", publish)
        self.assertIn("case .unknown:", publish)

    def test_retry_checks_current_session_and_queued_row(self) -> None:
        retry = between(MODEL, "public func retryQueueAction() async {", "public func refreshQueueAction() async {")
        self.assertIn("selectedSessionID == target.session", retry)
        self.assertIn("transcript.contains(where: { ($0.rowID == target.row || $0.id == target.entryID) && $0.queued != nil })", retry)


class R02AuthAndMutationFences(unittest.TestCase):
    def test_health_does_not_publish_connected_before_auth(self) -> None:
        start = between(MODEL, "private func performStart() async {", "/// `GET /v1/health` through the HTTP client")
        self.assertIn("latencyMS = max(0, Int(Date().timeIntervalSince(started) * 1000))", start)
        self.assertNotIn("if hostReachable {\n            connection = .connected", start)
        self.assertLess(start.index("await loadBots()"), start.index("connection = .connected"))
        self.assertIn("connection = .failed(\"Sign-in required for \\(hostName)\")", start)

    def test_category_write_and_reads_are_gated_and_scoped(self) -> None:
        write = between(MODEL, "private func writeBotCategories(", "public func addBotCategory(")
        self.assertIn("try requireRemoteAction()", write) if "try requireRemoteAction()" in write else self.assertIn("guard canPerformRemoteActions else", write)
        self.assertGreaterEqual(write.count("guard generation == cacheGeneration, diskCache === cache else"), 3)
        self.assertIn("throw RemoteActionUnavailable", write)
        cat = between(MODEL, "public func loadBotCategories() async {", "/// One write, to the host's")
        self.assertIn("guard token == categoryToken, generation == cacheGeneration, diskCache === cache else { return }", cat)
        self.assertIn("try requireRemoteAction()", MODEL)

    def test_roster_helpers_are_generation_fenced(self) -> None:
        roster = between(MODEL, "private func readHarnessRoster() async -> [HarnessBot] {", "private func loadLastRead()")
        self.assertIn("let generation = cacheGeneration", roster)
        self.assertIn("guard generation == cacheGeneration, diskCache === cache else {", roster)
        self.assertIn("rosterAnswerWasAuthoritative = true", roster)
        load = between(MODEL, "public func loadBots() async {", "/// The host's own roster")
        self.assertIn("if !rosterReadFailed, rosterAnswerWasAuthoritative {", load)
        self.assertIn("bots = merged", load)
        self.assertIn("await cache.storeBots(merged)", load)
        self.assertIn("guard generation == cacheGeneration, diskCache === cache else { return }", load)
        self.assertIn("guard !rosterReadFailed, rosterAnswerWasAuthoritative else { return }",
                      between(MODEL, "public func refreshHarnessRoster() async {", "/// Paint the cached third lines"))


class R03CacheConsistency(unittest.TestCase):
    def test_categories_cache_respects_chat_list_opt_out(self) -> None:
        store = between(CACHE, "public func storeCategories(_ categories: BotCategoryState) -> Bool {", "public func storePreviews(")
        self.assertIn("let preferences = storedPreferences()", store)
        self.assertIn("guard preferences.chatListEnabled else { return false }", store)
        self.assertIn("prepared", CACHE)


class R04ReconnectDeadline(unittest.TestCase):
    def test_sleeps_and_network_awaits_are_bounded_by_the_monotonic_deadline(self) -> None:
        recovery = between(MODEL, "private func scheduleLaunchRecovery() {", "/// The one place a socket transition")
        for token in ("let beforeSleep = Self.secondsRemaining(until: burstDeadline)",
                      "try? await Task.sleep(for: .seconds(min(Double(delay), beforeSleep)))",
                      "guard ContinuousClock.now < burstDeadline else { break }",
                      "let probeBudget = Self.secondsRemaining(until: burstDeadline)",
                      "self.runWithBudget(seconds: probeBudget,", "self.runWithBudget(seconds: startBudget,",
                      "switch startOutcome", "if self.startTask != nil { continue }"):
            self.assertIn(token, recovery)
        self.assertNotIn("Self.bounded", recovery)
        helper = between(MODEL, "private func runWithBudget(seconds: Double,", "private func scheduleLaunchRecovery()")
        controller = between(MODEL, "private final class BudgetController", "private func runWithBudget(seconds: Double,")
        self.assertIn("withCheckedContinuation", helper)
        self.assertIn("workToCancel?.cancel()", controller)
        self.assertIn("withTaskCancellationHandler", helper)


if __name__ == "__main__":
    unittest.main()
