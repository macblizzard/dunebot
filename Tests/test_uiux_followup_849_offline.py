"""Guards for the build-849 follow-up: cache-first iOS startup, offline reading, bounded
reconnect, route identity, Find layout commit, truthful live status, tool-run geometry and
scoped Settings reads. These pin source contracts only; device/UI acceptance remains NOT RUN
where a Mac/iOS runner is unavailable.
"""
from __future__ import annotations

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


def read(*parts: str) -> str:
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def between(text: str, start: str, end: str) -> str:
    begin = text.index(start)
    stop = text.index(end, begin + len(start))
    return text[begin:stop]


class S01CacheFirstStartup(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    GATE = read("Sources", "DuneAppKit", "LaunchGateView.swift")
    LIST = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")

    def test_gate_lifts_after_the_local_roster_consult_not_just_pairing(self) -> None:
        self.assertIn("hasLocalShell: localRosterLoaded", self.GATE)
        self.assertIn("@Published public private(set) var localRosterLoaded = false", self.MODEL)

    def test_hydrate_reads_the_host_scoped_cache_before_network(self) -> None:
        start = between(self.MODEL, "private func performStart() async {",
                        "/// `GET /v1/health` through the HTTP client's own endpoint.")
        self.assertLess(start.index("await hydrateLocalRoster()"), start.index("hostReachable = await probeHost()"))
        hydrate = between(self.MODEL, "public func hydrateLocalRoster() async {", "/// Read the bot directory")
        for part in ("let cache = diskCache", "await cache.preferences()", "preferences.chatListEnabled",
                     "await cache.chatList()", "guard generation == localRosterGeneration, diskCache === cache",
                     "applyCachedPreviews(document)", "rosterFromCache = true",
                     "cachedRosterSavedAt = Date(timeIntervalSince1970: document.savedAt)"):
            self.assertIn(part, hydrate)

    def test_failed_roster_does_not_clear_known_bots(self) -> None:
        load = between(self.MODEL, "public func loadBots() async {",
                       "/// The host's own roster, and the route each of its bots uses.")
        failure = between(load, "} else if botEvents == nil {", "if !rosterReadFailed { applyHarnessRoster(roster) }")
        self.assertNotIn("bots = []", failure)
        self.assertIn("if bots.isEmpty, let cached = await cache.chatList(), !cached.bots.isEmpty", failure)
        self.assertIn("rosterReadFailed = true", self.MODEL)

    def test_no_cache_shell_is_truthful_not_blank(self) -> None:
        self.assertIn('accessibilityIdentifier("roster.loading")', self.LIST)
        self.assertIn('accessibilityIdentifier("roster.offlineEmpty")', self.LIST)
        self.assertIn("Text(\"Connecting to \\(app.hostLabel)…\")", self.LIST)
        self.assertIn('Text("Offline — no cached bots yet")', self.LIST)

    def test_connection_strip_is_debounced_and_offers_retry_now(self) -> None:
        status = read("Apps", "DuneMobile", "Views", "MobileConnectionStatus.swift")
        self.assertIn("private struct MobileConnectionBannerHost: View", status)
        self.assertIn("private static let appearDelay = Duration.milliseconds(800)", status)
        self.assertIn("if isTransientAttempt {", status)
        banner = read("Sources", "DuneUI", "ConnectionBanner.swift")
        self.assertIn('TextButton("Retry now"', banner)


class S02OfflineReading(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")

    def test_durable_disk_paint_precedes_the_host_read(self) -> None:
        endless = between(self.MODEL, "public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {",
                          "public func resetEndlessSession(for botID: String)")
        self.assertLess(endless.index("paintDiskCopy(for: botID)"), endless.index("await openHarnessConversation(botID)"))
        self.assertIn("BotEventsClient.transcriptSession(for: botID)", between(self.MODEL, "private func paintDiskCopy", "/// Put the last cached copy"))

    def test_host_pages_are_cached_for_cold_offline_open(self) -> None:
        open_fn = between(self.MODEL, "private func openHarnessConversation(_ botID: String) async -> SessionID? {",
                          "/// How many rows one open reads.")
        self.assertIn("cacheTranscriptSoon(session)", open_fn)
        refresh = between(self.MODEL, "private func refreshHarnessTranscript(_ botID: String) async -> Bool {",
                          "/// One stored harness row as the transcript draws it.")
        self.assertIn("transcriptReloads += 1", refresh)
        self.assertLess(refresh.index("transcriptReloads += 1"), refresh.index("cacheTranscriptSoon(selectedSessionID)"))

    def test_cached_conversation_stays_open_when_host_read_fails(self) -> None:
        endless = between(self.MODEL, "public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {",
                          "public func resetEndlessSession(for botID: String)")
        self.assertIn("if opened == nil, transcriptOwner == botID, !transcript.isEmpty, let cachedID = selectedSessionID", endless)
        self.assertIn("return cachedID", endless)
        self.assertIn("guard self.transcriptOwner != botID || self.transcript.isEmpty else { return }", self.MODEL)

    def test_offline_sends_are_blocked_and_explained(self) -> None:
        send = between(self.MODEL, "public func send() async {", "public func ")
        self.assertIn("if !canPerformRemoteActions {", send)
        self.assertIn("public var canPerformRemoteActions: Bool", self.MODEL)
        self.assertIn("read-only until the host reconnects", send)
        self.assertIn("public var isOffline: Bool", self.MODEL)

    def test_uncached_conversation_has_a_specific_offline_state(self) -> None:
        self.assertIn("This conversation isn't available offline", self.SCREEN)
        self.assertIn('accessibilityIdentifier("conversation.retryNow")', self.SCREEN)
        self.assertIn('accessibilityIdentifier("conversation.backToBots")', self.SCREEN)
        self.assertIn("cachedSince: model.cachedTranscriptSavedAt ?? model.cachedRosterSavedAt", self.SCREEN)


class S03BoundedReconnect(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_burst_backoff_and_cooldown_are_bounded(self) -> None:
        self.assertIn("private static let reconnectBackoff: [TimeInterval] = [3, 6, 12, 24]", self.MODEL)
        self.assertIn("private static let reconnectCooldown: TimeInterval = 60", self.MODEL)
        self.assertIn("private static let reconnectMaxCooldown: TimeInterval = 300", self.MODEL)
        recovery = between(self.MODEL, "private func scheduleLaunchRecovery() {",
                           "/// The one place a socket transition may touch the connection.")
        self.assertIn("let burstDeadline = ContinuousClock.now.advanced(by: .seconds(Self.launchRecoveryWindow))", recovery)
        self.assertIn("for delay in Self.reconnectBackoff {", recovery)
        self.assertIn("try? await Task.sleep(for: .seconds(wait))", recovery)
        self.assertIn("self.nextReconnectAt = Date().addingTimeInterval(wait)", recovery)
        self.assertIn("while !Task.isCancelled {", recovery)

    def test_manual_retry_bypasses_cooldown_and_stop_cancels_it(self) -> None:
        retry = between(self.MODEL, "public func retryConnection() async {", "/// Bring the host connection up now")
        self.assertIn("launchRecoveryTask?.cancel()", retry)
        self.assertIn("nextReconnectAt = nil", retry)
        stop = between(self.MODEL, "public func stop() async {", "// MARK: The slow clock")
        self.assertIn("launchRecoveryTask?.cancel()", stop)
        self.assertIn("nextReconnectAt = nil", stop)
        self.assertIn("@Published public private(set) var nextReconnectAt: Date?", self.MODEL)


class S04RouteIdentityAndFences(unittest.TestCase):
    SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_reset_is_bound_to_the_dialog_presentation_and_owner(self) -> None:
        self.assertIn("@State private var resetIdentity: RouteIdentity?", self.SCREEN)
        self.assertIn("resetIdentity = currentIdentity; showResetConfirm = true", self.SCREEN)
        reset = between(self.SCREEN, "private func resetConversation(presenting presented: RouteIdentity? = nil) async {",
                        "// Clears this bot's stored id")
        self.assertIn("let target = presented ?? currentIdentity", reset)
        self.assertIn("guard target.origin == owner.origin, owner.origin == app.hostOrigin,", reset)
        self.assertIn("now.origin == target.origin, now.botID == bot.id", reset)

    def test_reset_and_rename_fence_every_await(self) -> None:
        host = between(self.MODEL, "private func startHostConversation(_ bot: BotID, announced: String) async {",
                       "/// Put the current conversation away")
        self.assertIn("let ownerEpoch = botEpoch", host)
        self.assertIn("guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, selectedBotID == bot else {", host)
        self.assertIn("discarded a stale conversation reset response", host)
        rename = between(self.MODEL, "public func renameConversation(", "public func setConversationHidden")
        self.assertIn("let ownerEpoch = botEpoch", rename)
        self.assertIn("guard ownerEpoch == botEpoch, ownerCache == cacheGeneration, bot == selectedBotID else { return false }", rename)


class S05FindLayoutCommit(unittest.TestCase):
    SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    CONTROLLER = read("Apps", "DuneMobile", "Chat", "ChatTranscriptController.swift")

    def test_find_waits_for_the_committed_height_and_cancels_stale_scrolls(self) -> None:
        body = between(self.SCREEN, "private func scrollToSearchResult()", "private var transcriptScroll")
        self.assertIn("searchScrollToken &+= 1", body)
        self.assertIn("ToolCardLayout.memberCenterOffset", body)
        self.assertIn("scrollController.committedHeight(containing: targetRunID)", body)
        self.assertIn("abs(height - expectedRunHeight) <= 0.5", body)
        self.assertIn("searchText == query, searchIndex == index", body)
        self.assertNotIn("Task.yield()", body)
        self.assertIn("func committedHeight(containing anchor: String) -> CGFloat?", self.CONTROLLER)
        self.assertIn("guard pendingRows == nil, !isApplying,", self.CONTROLLER)


class S06SettingsScopedReads(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_cache_measure_and_harness_board_are_scoped_to_host_generation(self) -> None:
        load = between(self.MODEL, "public func loadCacheState(force: Bool = false) async", "public func pointCache")
        self.assertIn("guard cacheStateLoadingStore != storeID else { return }", load)
        self.assertIn("guard diskCache === cache, generation == cacheGeneration else { return }", load)
        board = between(self.MODEL, "public func refreshHarnesses() async {", "/// What one driver's row is doing")
        self.assertIn("guard harnessBoardLoadingGeneration != generation else { return }", board)
        self.assertIn("guard generation == cacheGeneration, ObjectIdentifier(diskCache) == store else { return }", board)
        self.assertIn("cacheGeneration &+= 1", between(self.MODEL, "public func pointCache(at host: String", "public func nameHost"))


class S10TruthfulStatus(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    STATUS = read("Sources", "DuneUI", "WorkingStatus.swift")
    LIVE = read("Sources", "DuneAppKit", "LiveToolStore.swift")
    ROWS = read("Apps", "DuneMobile", "Chat", "ChatRowModel.swift")

    def test_no_running_call_clears_the_old_phrase(self) -> None:
        hold = between(self.STATUS, "private func holdStep(_ step: String?, token: String? = nil) async {", "public static func trimmedStep")
        self.assertIn("reel.clear()", hold)
        self.assertIn("if candidate == shown", self.STATUS)
        self.assertNotIn("guard let candidate, !candidate.isEmpty else { return 0 }", self.STATUS)

    def test_status_accessibility_speaks_its_real_line(self) -> None:
        self.assertIn('.accessibilityLabel(WorkingStatus.line(for: activity, step: reel.shown))', self.STATUS)
        self.assertNotIn('.accessibilityLabel("Dunebot is working")', self.STATUS)

    def test_tool_events_are_idempotent_and_cannot_resurrect(self) -> None:
        start = between(self.LIVE, "func start(callID: String", "func progress(callID: String")
        self.assertIn("guard next.isRunning else { return }", start)
        progress = between(self.LIVE, "func progress(callID: String", "func complete(callID: String")
        self.assertIn("tools[index].isRunning", progress)
        complete = between(self.LIVE, "func complete(callID: String", "func clear()")
        self.assertIn("guard tools[index].isRunning else { return }", complete)

    def test_activity_and_phrase_share_provider_aliases(self) -> None:
        phrase = read("Sources", "DuneKit", "ToolPhrase.swift")
        avatar = read("Sources", "DuneKit", "BotAvatarActivity.swift")
        self.assertIn("public static func canonicalName(_ name: String) -> String", phrase)
        self.assertIn("let canonical = Self.canonicalToolName(tool)", avatar)
        self.assertIn("public static let toolAliases: [String: String]", avatar)
        self.assertIn("BotAvatarActivity.canonicalToolName(name)", phrase)

    def test_streaming_status_height_scales_with_dynamic_type(self) -> None:
        streaming = between(self.ROWS, "private static func makeStreamingRow", "static let streamingSearchID")
        self.assertIn("WorkingStatus.avatarSide", streaming)
        self.assertIn("WorkingStatus.lineHeight", streaming)
        self.assertNotIn("let statusHeight: CGFloat = 26", streaming)


class S11ToolRunGeometryAndAnchor(unittest.TestCase):
    ROWS = read("Apps", "DuneMobile", "Chat", "ChatRowModel.swift")
    VIEW = read("Apps", "DuneMobile", "Chat", "ChatRowView.swift")
    CONTROLLER = read("Apps", "DuneMobile", "Chat", "ChatTranscriptController.swift")

    def test_one_shared_geometry_contract_for_rows_render_and_find(self) -> None:
        layout = between(self.ROWS, "enum ToolCardLayout {", "\n}\n")
        self.assertIn("static func headerHeight() -> CGFloat", layout)
        self.assertIn("static func cardHeight(entry: TranscriptEntry, expanded: Bool, cardWidth: CGFloat) -> CGFloat", layout)
        self.assertIn("static func runHeight(run: ToolRun, expanded: Bool, expandedTools: Set<String>,", layout)
        self.assertIn("let gaps = interCardGap + CGFloat(max(0, run.entries.count - 1)) * interCardGap", layout)
        self.assertIn("header + gaps + cards", layout)
        self.assertNotIn("max(40, summaryHeight + 26)", layout)
        self.assertIn("ToolCardLayout.cardWidth(rowWidth: rowWidth)", self.VIEW)
        self.assertIn("ToolCardLayout.bodyContentHeight(output: output, cardWidth: cardWidth)", self.VIEW)
        self.assertIn("ToolBodyView.numberedLines(output)", layout)

    def test_group_fingerprint_includes_member_expansion(self) -> None:
        draft = between(self.ROWS, "case .toolRun(let run):", "case .entry(let entry):")
        self.assertIn("memberExpansion", draft)
        self.assertIn("config.expandedTools", draft)
        self.assertIn("ToolCardLayout.runHeight", draft)

    def test_old_anchor_is_captured_before_height_table_and_rows_mutate(self) -> None:
        apply = between(self.CONTROLLER, "func apply(rows newRows: [ChatTableRow]) {", "private func finishApply()")
        capture = apply.index("let priorAnchor = following ? nil : captureAnchor()")
        update = apply.index("updateHeightCache(newRows)", capture)
        self.assertLess(capture, update)
        self.assertIn("let anchor = following ? nil : priorAnchor", apply)
        self.assertNotIn("captureAnchor()", apply[update:])


class S12CacheOpenAndStreamCopy(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_memory_cache_miss_logs_once_per_visit_and_usage_refresh_follows_a_hit(self) -> None:
        restore = between(self.MODEL, "public func restoreConversation(for botID: String) -> Bool {", "private func ")
        self.assertIn("lastCacheMissBot != botID || lastCacheMissVisit != openGeneration", restore)
        self.assertLess(restore.index("guard let snapshot = conversationCache[botID] else {"),
                        restore.index("requestUsageRefresh(for: botID)"))
        self.assertIn("checking disk", restore)


if __name__ == "__main__":
    unittest.main()
