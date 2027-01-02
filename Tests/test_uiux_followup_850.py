"""Build 850 follow-up guards: queue integrity (I01), identity/cache scope (I02), first-frame
categories (I03), Markdown previews (I08), Find/geometry correction (I07), reconnect/auth
readiness (I05) and live-status token semantics (I06). Source contracts only; device evidence is
reported separately as NOT RUN where no physical iPhone is available.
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


class I01QueueIntegrity(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    SCREEN = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
    STRIP = read("Apps", "DuneMobile", "Views", "QueuedStrip.swift")
    CLIENT = read("Sources", "DuneKit", "EndlessSessionPointer.swift")

    def test_queue_operations_are_typed_and_not_the_generic_send_error(self) -> None:
        self.assertIn("public enum QueueActionKind: String, Sendable, Equatable", self.MODEL)
        self.assertIn("public struct QueueActionFailure: Identifiable, Equatable, Sendable", self.MODEL)
        self.assertIn("@Published public private(set) var queueOperationInFlight: QueueOperationInFlight?", self.MODEL)
        self.assertIn("public func editQueuedMessage(_ entry: TranscriptEntry) async", self.MODEL)
        edit = between(self.MODEL, "public func editQueuedMessage(_ entry: TranscriptEntry) async {",
                       "/// Delete a waiting message.")
        self.assertIn("guard beginQueueOperation(kind: .edit, target: target) != nil else { return }", edit)
        self.assertIn("try await client.deleteQueuedMessage(bot: target.bot, row: target.row)", edit)
        self.assertIn("queuedEditedText = target.text", edit)
        self.assertNotIn("lastSendError", edit, "a queue failure never occupies the generic send slot")

    def test_queue_refresh_holds_the_operation_until_reconciliation_finishes(self) -> None:
        refresh = between(self.MODEL, "public func refreshQueueAction()", "private func reconcileQueue(")
        before = refresh.split("await reconcileQueue(after: target)")[0]
        self.assertIn("guard let token = claimQueueOperation(kind: kind, target: target)", before)
        self.assertIn("defer { endQueueOperation(token: token) }", before)
        claim = between(self.MODEL, "private func claimQueueOperation(", "private func endQueueOperation(")
        self.assertIn("guard queueOperationInFlight == nil", claim)
        self.assertIn("queueOperationInFlight = QueueOperationInFlight(", claim)
        self.assertIn("busy: model.queueOperationInFlight != nil", self.SCREEN)

    def test_edit_and_retry_protect_a_different_draft_before_removal(self) -> None:
        begin = between(self.MODEL, "private func beginQueueOperation(", "private func endQueueOperation(")
        before_claim = begin.split("let token = UUID()")[0]
        self.assertIn("if kind == .edit, !draft.isEmpty, draft != target.text {", before_claim)
        self.assertIn("return nil", before_claim.split("publishQueueFailure(")[1])
        for method in ("editQueuedMessage", "retryQueueAction"):
            before_delete = between(self.MODEL, "public func " + method + "(", "try await client.deleteQueuedMessage")
            self.assertIn("guard beginQueueOperation(", before_delete)

    def test_acknowledged_edit_preserves_text_entered_during_removal(self) -> None:
        delivery = between(self.SCREEN, "if let text = model.consumeQueuedEditedText()", "while !Task.isCancelled")
        self.assertIn("if !model.draft.isEmpty, model.draft != text {", delivery)
        self.assertIn(r'model.draft = text + "\n\n" + model.draft', delivery)
        self.assertNotIn("adoptQueuedText(text)", delivery)
        self.assertIn("adoptQueuedText(copy)", self.SCREEN)

    def test_edit_never_touches_the_draft_before_confirmed_removal(self) -> None:
        screen = between(self.SCREEN, "if !model.queuedEntries.isEmpty {", "// Waiting approvals")
        self.assertIn("onEdit: { entry in Task { await model.editQueuedMessage(entry) } }", screen)
        self.assertNotIn("model.draft = entry.text", screen)
        self.assertIn(".task(id: model.queuedEditedText)", self.SCREEN)
        adopt = between(self.SCREEN, "private func adoptQueuedText(_ text: String) {", "/// Queue operations have their own")
        self.assertIn("existing.isEmpty || model.draft == text", adopt)
        self.assertIn("showReplaceDraftConfirm = true", adopt)
        self.assertIn("queueActionFailureBar(failure)", self.SCREEN)
        bar = between(self.SCREEN, "private func queueActionFailureBar(", "private func sendErrorBar")
        self.assertIn('TextButton("Copy as new message"', bar)
        self.assertIn('TextButton("Refresh queue"', bar)
        self.assertIn("Text(failure.message)", bar)
        self.assertNotIn("model.send()", bar, "a queue failure Retry must never send the composer draft")

    def test_conflict_is_reconciled_not_blindly_retried(self) -> None:
        handler = between(self.MODEL, "private func handleQueueFailure(kind: QueueActionKind", "private func publishQueueOutcome(")
        self.assertIn("let conflictOrAmbig = status == 409 || status == 404 || status == nil", handler)
        self.assertIn("let outcome = await reconcileQueue(after: target)", handler)
        outcome = between(self.MODEL, "private func publishQueueOutcome(", "    public func hostUsageSummary")
        for literal in ('"This message is no longer queued."', '"Retry removal"', '"Try send now again"',
                        'outcome \\(outcome.rawValue)'):
            self.assertIn(literal, outcome)
        reconcile = between(self.MODEL, "private func reconcileQueue(after target: QueueTarget) async", "private func applyQueueReconcilePage")
        self.assertIn("events.transcript(bot: target.bot", reconcile)
        self.assertIn("guard queueTargetIsViewing(target) else { return .stale }", reconcile)
        self.assertIn("return row.queued == nil ? .promoted : .stillQueued", reconcile)
        self.assertIn('case .stillQueued:', outcome)
        self.assertIn('case .promoted:', outcome)
        self.assertIn('case .gone:', outcome)
        # Diagnostics log operation/row/status/outcome/timing/token, never message text.
        self.assertIn("token \\(token.uuidString.prefix(8))", self.MODEL)
        self.assertNotIn("target.text", between(self.MODEL, "private func handleQueueFailure", "private func publishQueueOutcome"))

    def test_retry_queue_action_only_calls_queue_endpoints(self) -> None:
        retry = between(self.MODEL, "public func retryQueueAction() async {", "/// Refresh the queue authoritatively")
        self.assertIn("client.sendQueuedMessageNow(bot: target.bot, row: target.row)", retry)
        self.assertIn("client.deleteQueuedMessage(bot: target.bot, row: target.row)", retry)
        self.assertNotIn("model.send()", retry)
        self.assertNotIn("await send()", retry)

    def test_queue_controls_disable_while_busy_or_offline(self) -> None:
        self.assertIn("busy: model.queueOperationInFlight != nil || !model.canPerformRemoteActions", self.SCREEN)
        self.assertIn("cached: !model.canPerformRemoteActions", self.SCREEN)
        self.assertEqual(self.STRIP.count(".disabled(busy || cached)"), 3)
        self.assertIn('Text(cached ? "CACHED QUEUE · \\(entries.count)" : "QUEUED · \\(entries.count)")', self.STRIP)

    def test_host_conflict_errors_are_typed_for_queue_routes(self) -> None:
        delete = between(self.CLIENT, "public func deleteQueuedMessage(bot: String, row: Int64) async throws {",
                         "public func sendQueuedMessageNow")
        self.assertIn("catch Failure.rejected(let status, let detail)", delete)
        self.assertIn("throw BotEventsError.hostRefused(status: status", delete)


class I02AuthorizationAndScope(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    ENV = read("Apps", "DuneMobile", "App/AppEnvironment.swift")
    HOST = read("Apps", "DuneMobile", "App/PairedHost.swift")
    ATTACH = read("Sources", "DuneKit", "AttachmentImageStore.swift")
    VAULT = read("Sources", "DuneKit/SentAttachment.swift")

    def test_health_is_not_authorization(self) -> None:
        self.assertIn("public enum HostAuthorization: Equatable, Sendable", self.MODEL)
        self.assertIn("case unknown", self.MODEL)
        self.assertIn("case authorized", self.MODEL)
        self.assertIn("case authRequired", self.MODEL)
        self.assertIn("public var canPerformRemoteActions: Bool", self.MODEL)
        guard = between(self.MODEL, "public var canPerformRemoteActions: Bool {", "/// User-facing reason")
        self.assertIn("connection.isLive && hostAuthorization == .authorized && !isOffline", guard)
        self.assertIn("if Self.isAuthenticationRefusal(error) { hostAuthorization = .authRequired }", self.MODEL)
        self.assertIn("if self.hostAuthorization == .authRequired { return }", self.MODEL)
        self.assertIn("if self.hostAuthorization == .authRequired { return }\n                    if self.connection.isLive { return }", self.MODEL)

    def test_remote_writes_are_gated_centrally(self) -> None:
        for anchor in ("public func send() async {", "public func cancelQueued(", "public func editQueuedMessage(",
                       "public func sendQueuedNow(", "public func resetConversation() async {",
                       "public func archiveConversation() async {", "public func renameConversation(",
                       "public func setReaction(_ emoji: String?, for key: ReactionKey) async {",
                       "private func deliver(_ result: JSONValue"):
            block = between(self.MODEL, anchor, "    public func " if anchor.startswith("public func") and "deliver" not in anchor else "\n    }\n")
            self.assertIn("canPerformRemoteActions", block, anchor)

    def test_cache_and_attachment_scopes_include_the_authenticated_account(self) -> None:
        self.assertIn("var cacheScope: String {", self.HOST)
        self.assertIn("origin + \"#account:\" + who", self.HOST)
        self.assertIn("origin + \"#device:\" + deviceID", self.HOST)
        self.assertIn("model.pointCache(at: record.cacheScope, name: record.displayName)", self.ENV)
        self.assertIn("model.pointCache(at: store.host?.cacheScope ?? host.cacheScope, name: host.displayName)", self.ENV)
        self.assertIn("model.pointCache(at: open.cacheScope, name: open.displayName)", self.ENV)
        self.assertIn("AttachmentImageStore.setScope(host)", self.MODEL)
        self.assertIn("SentAttachmentVault.setScope(host)", self.MODEL)
        self.assertIn("public static func setScope(_ value: String)", self.ATTACH)
        self.assertIn("public static func setScope(_ value: String)", self.VAULT)
        self.assertIn("CacheKey.fileName(for: activeScope)", self.ATTACH)
        self.assertIn("CacheKey.fileName(for: activeScope)", self.VAULT)
        self.assertIn("storageScope = host", self.MODEL)
        for key in ("lastReadKey", "hiddenKey", "botActivityKey", "botCategoriesKey", "pinnedBotsKey"):
            line = next(l for l in self.MODEL.splitlines() if f"private var {key}:" in l)
            self.assertIn("storageScope", line, key)


class I03FirstFrameCategories(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    MODELS = read("Sources", "DuneKit/CacheModels.swift")
    STORE = read("Sources", "DuneKit/CacheStore.swift")

    def test_cached_roster_keeps_category_membership_and_definitions(self) -> None:
        self.assertIn("public var category: String?", self.MODELS)
        self.assertIn("category = bot.category", self.MODELS)
        self.assertIn("category: category", self.MODELS)
        self.assertIn("public var categories: BotCategoryState?", self.MODELS)
        self.assertIn("public func storeCategories(_ categories: BotCategoryState) -> Bool", self.STORE)
        hydrate = between(self.MODEL, "public func hydrateLocalRoster() async {", "/// Read the bot directory")
        self.assertIn("if let categories = document.categories {\n                // The roster and its group definitions came from one cached document", hydrate)
        self.assertIn("botCategoryState = categories", hydrate)
        self.assertIn("ensureCategoryDefinitionsForCachedBots(cached)", hydrate)
        ensure = between(self.MODEL, "private func ensureCategoryDefinitionsForCachedBots(", "/// Load this host's cached bot roster")
        self.assertIn("guard let name = bot.category, !name.isEmpty, !known.contains(name)", ensure)
        self.assertIn("BotCategoryState(categories: botCategoryState.categories + extras", ensure)

    def test_categories_are_persisted_with_the_roster_snapshot(self) -> None:
        apply = between(self.MODEL, "private func applyBotCategories(_ state: BotCategoryState) {", "/// Read the host's groups.")
        self.assertIn("cacheCategoriesSoon(state)", apply)
        cache = between(self.MODEL, "private func cacheCategoriesSoon(_ state: BotCategoryState) {", "/// Read the host's groups.")
        self.assertIn("let cache = diskCache", cache)
        self.assertIn("self.cacheGeneration == generation, self.diskCache === cache", cache)
        self.assertIn("await cache.storeCategories(state)", cache)


class I08MarkdownPreviews(unittest.TestCase):
    PREVIEW = read("Sources", "DuneKit/MarkdownPreview.swift")
    MODEL = read("Sources", "DuneAppKit/AppModel.swift")
    TESTS = read("Tests", "DuneKitTests", "MarkdownPreviewTests.swift")

    def test_one_projection_used_by_every_preview_path(self) -> None:
        self.assertIn("return MarkdownPreview.line(text, limit: 120)", self.MODEL)
        self.assertIn("if let line = Self.previewLine(row.previewLine)", self.MODEL)
        self.assertIn("botPreviews[row.id] = line", self.MODEL)
        self.assertIn("botPreviewRaw[row.id] = row.previewLine", self.MODEL)
        for marker in ("replaceLinks(in: text, image: true)", "replaceLinks(in: text, image: false)",
                       "stripMarkers(text, marker: \"**\")", "stripSingle(text, marker: \"_\")",
                       r'let source = text.replacingOccurrences(of: "\r\n", with: "\n")'):
            self.assertIn(marker, self.PREVIEW)
        self.assertIn("**Done** — updated `config.yml`", self.TESTS)
        self.assertIn("my_file.txt and 2 * 3 = 6", self.TESTS)


class I07FindAndGeometry(unittest.TestCase):
    CONTROLLER = read("Apps/DuneMobile/Chat/ChatTranscriptController.swift")
    SCREEN = read("Apps/DuneMobile/Views/ConversationScreen.swift")
    MODEL = read("Apps/DuneMobile/Chat/ChatRowModel.swift")

    def test_find_compares_content_height_not_gap_plus_content(self) -> None:
        self.assertIn("let contentHeight: CGFloat", self.CONTROLLER)
        self.assertIn("contentHeight: row.layout.contentHeight", self.SCREEN)
        committed = between(self.CONTROLLER, "func committedHeight(containing anchor: String) -> CGFloat? {", "private func finishApply()")
        self.assertIn("return rows[index].contentHeight", committed)

    def test_geometry_contract_and_old_anchor_order(self) -> None:
        self.assertIn("enum ToolCardLayout", self.MODEL)
        apply = between(self.CONTROLLER, "func apply(rows newRows: [ChatTableRow]) {", "private func finishApply()")
        capture = apply.index("let priorAnchor = following ? nil : captureAnchor()")
        update = apply.index("updateHeightCache(newRows)", capture)
        self.assertLess(capture, update)


class I06StatusTokenAndReconnect(unittest.TestCase):
    STATUS = read("Sources/DuneUI/WorkingStatus.swift")
    MODEL = read("Sources/DuneAppKit/AppModel.swift")

    def test_only_the_same_active_call_uses_the_dwell(self) -> None:
        reel = between(self.STATUS, "public struct WorkingStepReel", "\n}\n")
        self.assertIn("private var shownToken: String?", reel)
        self.assertIn("public mutating func offer(_ candidate: String?, token: String? = nil, at now: Date) -> TimeInterval", reel)
        self.assertIn("if let token, let shownToken, token != shownToken {", reel)
        self.assertIn("self.shownToken = token", reel)
        self.assertIn(".task(id: \"\\(activity.rawValue)|\\(step ?? \"\")|\\(stepToken ?? \"\")\")", self.STATUS)

    def test_reconnect_deadline_is_monotonic_and_stops_on_auth_or_tls(self) -> None:
        recovery = between(self.MODEL, "private func scheduleLaunchRecovery() {", "/// The one place a socket transition may touch the connection.")
        self.assertIn("let burstDeadline = ContinuousClock.now.advanced(by: .seconds(Self.launchRecoveryWindow))", recovery)
        self.assertIn("guard ContinuousClock.now < burstDeadline else { break }", recovery)
        self.assertIn("let beforeSleep = Self.secondsRemaining(until: burstDeadline)", recovery)
        self.assertIn("min(Double(delay), beforeSleep)", recovery)
        self.assertIn("self.runWithBudget(seconds: probeBudget", recovery)
        self.assertIn("self.runWithBudget(seconds: startBudget", recovery)
        self.assertNotIn("Self.bounded", recovery)
        self.assertIn("if !reachable, self.probeWasPermanentFailure {", recovery)
        self.assertIn("case .serverCertificateUntrusted, .serverCertificateHasBadDate,", self.MODEL)
        self.assertIn(".secureConnectionFailed, .cancelled:", self.MODEL)


if __name__ == "__main__":
    unittest.main()


class I04DurableOfflineReading(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    ENV_CLIENT = read("Sources", "DuneKit", "BotEventsClient.swift")

    def test_cached_age_and_approvals_are_not_treated_as_live(self) -> None:
        reset = between(self.MODEL, "private func resetForBotSwitch() {", "/// The host's own timestamp for the newest message")
        self.assertIn("cachedTranscriptSavedAt = nil", reset)
        self.assertIn("turnSerial &+= 1", reset)
        restore = between(self.MODEL, "public func restoreConversation(for botID: String) -> Bool {", "/// Put the pill's memory of this bot")
        self.assertIn("pendingRequests = []", restore)
        self.assertNotIn("pendingRequests = snapshot.openRequests", restore)
        paint = between(self.MODEL, "private func paintDiskCopy(for botID: String) async -> Bool {", "/// Put the last cached copy")
        self.assertIn("let preferences = await diskCache.preferences()", paint)
        self.assertIn("guard preferences.messagesEnabled else {", paint)
        self.assertIn("disk transcript cache disabled", paint)
        self.assertIn("disk transcript miss for", paint)
        self.assertIn("not cached, evicted or corrupt", paint)

    def test_cache_writes_are_store_scoped_and_bounded(self) -> None:
        cache = between(self.MODEL, "private func cacheTranscriptSoon(_ id: SessionID?) {", "/// Paint the on-disk copy")
        self.assertIn("let cache = diskCache", cache)
        self.assertIn("CacheWriteKey(store: ObjectIdentifier(cache), session: id)", cache)
        self.assertIn("cacheWrites.enqueue", cache)


class I06TransportAndTerminalFence(unittest.TestCase):
    CLIENT = read("Sources", "DuneKit", "BotEventsClient.swift")
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_heartbeat_is_monotonic_and_bytes_are_distinct_from_frames(self) -> None:
        self.assertIn("private var lastByteInstant = ContinuousClock.now", self.CLIENT)
        self.assertIn("private static let maxStreamLineBytes = 4 * 1024 * 1024", self.CLIENT)
        self.assertIn("lastByteInstant = ContinuousClock.now", self.CLIENT)
        stale = between(self.CLIENT, "private func streamIsStale(bot: String, generation gen: Int) -> Bool {",
                        "/// The 20-second line")
        self.assertIn("lastByteInstant.duration(to: .now)", stale)
        self.assertIn("guard silent >= .seconds(Int(Self.heartbeatTimeout))", stale)
        parser = between(self.CLIENT, "for try await byte in bytes {", "if gen == generation, let id = parser.lastEventID { resumeID = id }")
        self.assertIn("lastByteInstant = ContinuousClock.now", parser)
        self.assertIn("guard line.count < Self.maxStreamLineBytes else {", parser)
        self.assertIn("throw BotEventsError.malformedResponse", parser)
        quiet = between(self.CLIENT, "private func noteQuietStream(bot: String, generation gen: Int) {", "/// One frame, into the model")
        self.assertIn("has carried no complete event frame for", quiet)
        self.assertIn("quiet-stream notice only", quiet)
        self.assertNotIn("the turn is still working", quiet)

    def test_late_turn_snapshot_cannot_overwrite_a_newer_turn(self) -> None:
        refresh = between(self.MODEL, "private func refreshHarnessTurnState(_ bot: BotID, evenWhileSending: Bool = false) async {",
                          "/// Retry a dropped connection")
        self.assertIn("let serial = turnSerial", refresh)
        self.assertGreater(refresh.index("let serial = turnSerial"),
                           refresh.index("guard evenWhileSending || !sending else { return }"))
        guard = refresh.split("guard let status = try? await events.turnStatus(bot: bot) else { return }", 1)[1]
        self.assertIn("serial == turnSerial", guard)
        self.assertIn("discarded a stale turn snapshot", guard)
        begin = between(self.MODEL, "private func beginLiveTurn() {", "/// Where this turn's rows begin")
        self.assertIn("turnSerial &+= 1", begin)


class I09ResidualScopeAndCancellation(unittest.TestCase):
    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
    ENV = read("Apps", "DuneMobile", "App/AppEnvironment.swift")

    def test_context_usage_and_faces_are_account_scoped(self) -> None:
        self.assertIn('private var contextUsageKey: String { "dunebot.contextUsage.\\(storageScope)" }', self.MODEL)
        self.assertIn("botFaceCacheKey(host.cacheScope)", self.ENV)
        self.assertNotIn("botFaceCacheKey(host.host)", self.ENV)

    def test_cache_preference_awaits_are_fenced_to_the_originating_store(self) -> None:
        for fn in ("public func setCacheSection(_ section: CacheSection, enabled: Bool) async {",
                   "public func setCacheChatLimit(_ chats: Int) async {"):
            block = between(self.MODEL, fn, "    /// Delete everything this device cached" if "Section" in fn else "    /// Delete everything this device cached")
            self.assertIn("let cache = diskCache", block, fn)
            self.assertIn("let generation = cacheGeneration", block, fn)
            self.assertIn("guard diskCache === cache, cacheGeneration == generation else { return }", block, fn)

    def test_cancelled_refreshes_are_not_logged_as_failures(self) -> None:
        helper = between(self.MODEL, "private func noteRefreshFailure(_ what: String, error: Error, category: String) {",
                         "/// Whether a remote mutation may be sent")
        self.assertIn("if error is CancellationError {", helper)
        self.assertIn("cancelled", helper)
        self.assertIn("hostAuthorization = .authRequired", helper)
        self.assertIn("failed:", helper)
        for call in ('noteRefreshFailure("GET /v1/bots"', 'noteRefreshFailure("bots.previews"',
                     'noteRefreshFailure("categories read"'):
            self.assertIn(call, self.MODEL)


class I02ComposerOpenRegression(unittest.TestCase):
    """Build 851 regression: the post-open guard rejected a legitimate session-id epoch bump."""

    MODEL = read("Sources", "DuneAppKit", "AppModel.swift")

    def test_open_returns_session_after_the_host_assigns_it(self) -> None:
        endless = between(self.MODEL, "public func endlessSession(for botID: String, select: Bool = true) async -> SessionID? {",
                          "public func resetEndlessSession(for botID: String)")
        after = endless.split("let opened = await openHarnessConversation(botID)", 1)[1]
        self.assertIn("guard !Task.isCancelled, selectedBotID == botID, generation == openGeneration else { return nil }", after)
        self.assertIn("epoch = navigationEpoch", after)
        self.assertNotIn("guard navigationIsCurrent(epoch, bot: botID), generation == openGeneration else { return nil }", after)

    def test_memory_restore_is_once_per_visit(self) -> None:
        restore = between(self.MODEL, "public func restoreConversation(for botID: String) -> Bool {", "/// Put the pill's memory")
        self.assertIn("if lastRestoreAttemptBot == botID, lastRestoreAttemptVisit == openGeneration { return false }", restore)
        self.assertIn("lastRestoreAttemptBot = botID", restore)
        self.assertIn("lastRestoreAttemptVisit = openGeneration", restore)
