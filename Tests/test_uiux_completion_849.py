"""Guards for the build-848 final UI completion batch (G01-G06 / O01-O06).

Every check pins a deliberate behavioural contract, not a file count. Device-only gates
(iPhone launches, live glass recording, physical-device performance) are recorded in
docs/UIUX-COMPLETION-849.md as NOT RUN rather than claimed here.
"""
from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


def read(*parts: str) -> str:
    return (ROOT.joinpath(*parts)).read_text(encoding="utf-8")


def between(text: str, start: str, end: str) -> str:
    begin = text.index(start)
    stop = text.index(end, begin + len(start))
    return text[begin:stop]


class O01FalseLoginAndCredentialRestore(unittest.TestCase):
    def test_keychain_distinguishes_missing_from_unavailable(self) -> None:
        secrets = read("Apps", "DuneMobile", "App", "Secrets.swift")
        self.assertIn("enum SecretLookup", secrets)
        self.assertIn("case unavailable", secrets)
        self.assertIn("func lookup(_ key: String) -> SecretLookup", secrets)
        self.assertIn("case errSecItemNotFound:", secrets)
        self.assertIn("errSecInteractionNotAllowed", secrets)
        self.assertIn("return .unavailable", secrets)
        self.assertIn("default:\n            // Any other Keychain failure", secrets)
        self.assertIn("return .unavailable", between(secrets, "default:", "}"))

    def test_host_store_keeps_saved_host_open_while_keychain_is_unreadable(self) -> None:
        host = read("Apps", "DuneMobile", "App", "PairedHost.swift")
        self.assertIn("@Published private(set) var credentialRestorePending = false", host)
        init = between(host, "migrateLegacyCredentialIfNeeded()", "// MARK: The credential")
        self.assertIn("switch credentialState(for: candidate)", init)
        self.assertIn("case .unavailable:", init)
        self.assertIn("credentialRestorePending = true", init)
        self.assertIn("case .present:", init)
        self.assertIn("func retryCredentialRestore() -> Bool", host)
        self.assertIn("func credentialState(for record: PairedHost) -> CredentialState", host)
        self.assertIn("credentialState(for: record) != .absent", host)

    def test_environment_retries_without_showing_login_and_exposits_pending(self) -> None:
        env = read("Apps", "DuneMobile", "App", "AppEnvironment.swift")
        self.assertIn("var isCredentialRestorePending: Bool { store.credentialRestorePending }", env)
        self.assertIn("if store.credentialRestorePending { return .connecting }", env)
        self.assertIn("if model.connection.isLive, model.hostAuthorization == .unknown, model.botEvents != nil {", env)
        self.assertIn("private func scheduleCredentialRestore()", env)
        self.assertIn("func restoreCredentialIfNeeded() async", env)
        self.assertIn("if store.credentialRestorePending {\n            scheduleCredentialRestore()\n            return\n        }", env)
        self.assertIn("guard !store.credentialRestorePending, let creds = await box.credentials() else { return }", env)
        self.assertIn("guard !store.credentialRestorePending else {\n            scheduleCredentialRestore()\n            return false\n        }", env)
        self.assertNotIn("keychainWriteFailed", env)

    def test_ios_resumes_restore_on_foreground_and_protected_data_available(self) -> None:
        app = read("Apps", "DuneMobile", "DuneMobileApp.swift")
        self.assertIn("UIApplication.protectedDataDidBecomeAvailableNotification", app)
        self.assertIn("Task { await app.restoreCredentialIfNeeded() }", app)
        self.assertIn("if phase == .active {\n                    Task { await app.updates.check() }\n                    Task { await app.restoreCredentialIfNeeded() }\n                }", app)


class O05FastReadyLaunch(unittest.TestCase):
    def test_verified_local_shell_releases_the_splash_immediately(self) -> None:
        readiness = read("Sources", "DuneKit", "LaunchReadiness.swift")
        self.assertIn("public var hasLocalShell: Bool", readiness)
        self.assertIn("if signals.hasLocalShell {\n            phase = .ready\n            return phase\n        }", readiness)
        gate = read("Sources", "DuneAppKit", "LaunchGateView.swift")
        # Build 849 follow-up S01: the gate lifts when the local roster consult finishes, not
        # merely because a host is paired (which showed an empty shell before the cache painted).
        self.assertIn("hasLocalShell: localRosterLoaded", gate)
        tests = read("Tests", "DuneKitTests", "LaunchReadinessTests.swift")
        self.assertIn("testAVerifiedLocalShellLeavesTheSplashWithoutWaitingForTheHost", tests)
        self.assertIn("hasLocalShell: true", tests)

    def test_no_fixed_splash_hold_blocks_a_verified_local_shell(self) -> None:
        readiness = read("Sources", "DuneKit", "LaunchReadiness.swift")
        body = between(readiness, "if signals.hasLocalShell {", "let elapsed = now")
        self.assertIn("phase = .ready", body)
        self.assertNotIn("minimumVisible", body)


class O02RealGlassHeader(unittest.TestCase):
    def test_header_uses_real_blur_and_covers_status_bar_through_floating_header(self) -> None:
        table = read("Apps", "DuneMobile", "Views", "TranscriptTable.swift")
        controller = read("Apps", "DuneMobile", "Chat", "ChatTranscriptController.swift")
        backdrop = read("Sources", "DuneUI", "ProgressiveHeaderBackdrop.swift")
        for source in (table, controller):
            self.assertIn("ChatChromeGeometry.headerBackdropHeight(safeTop: safeTop", source)
            self.assertIn("standIn.frame = CGRect(x: 0, y: 0, width: bounds.width, height: headerBand)", source)
        self.assertIn("UIBlurEffect(style: material)", backdrop)
        self.assertIn("effectView.layer.mask = fadeMaskLayer", backdrop)
        self.assertNotIn("blurHost.layer.mask", backdrop)
        self.assertIn("effectView.layer.mask = fadeMaskLayer", backdrop)
        self.assertIn("fadeMaskLayer.locations = [0, 0.42, 0.72, 1]", backdrop)
        self.assertIn("case .solidFallback:", backdrop)
        self.assertIn("case .blurWithContrastVeil:", backdrop)
        self.assertIn("isUserInteractionEnabled = false", backdrop)
        self.assertIn("UIAccessibility.isDarkerSystemColorsEnabled", backdrop)
        self.assertIn("UIAccessibility.darkerSystemColorsStatusDidChangeNotification", backdrop)

    def test_solid_fallback_is_documented_as_the_fallback(self) -> None:
        backdrop = read("Sources", "DuneUI", "ProgressiveHeaderBackdrop.swift")
        self.assertIn("Reduce Transparency needs a readable surface", backdrop)
        self.assertIn("Increase Contrast alone keeps the real blur", backdrop)


class O03HomePillOrder(unittest.TestCase):
    def test_usage_more_settings_left_to_right(self) -> None:
        ios = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
        pill = between(ios, "private var bottomPill: some View", "private func pillButton")
        usage = pill.index("botList.usage")
        more = pill.index("botList.more")
        settings = pill.index("botList.settings")
        self.assertLess(usage, more)
        self.assertLess(more, settings, "Settings must be the final/rightmost home pill button")
        self.assertEqual(pill.count("pillButton("), 3)


class O04NotificationsDrawerMarkAllRead(unittest.TestCase):
    def test_action_lives_only_in_the_waiting_inbox_with_disabled_state(self) -> None:
        inbox = read("Sources", "DuneUI", "WaitingBotsInbox.swift")
        self.assertIn('Label("Mark all as read", systemImage: "checkmark.circle")', inbox)
        self.assertIn("if let onMarkAllRead {", inbox)
        self.assertIn(".disabled(!canMarkAllRead)", inbox)
        self.assertIn('accessibilityIdentifier("waiting.markAllRead")', inbox)
        self.assertIn("public static func sheetHeight(for rowCount: Int, hostUpdate: Bool = false,", inbox)
        self.assertIn("markAllRead: Bool = false", inbox)
        self.assertIn("let clear = markAllRead ? Geometry.touchTarget + 2 : 0", inbox)

        ios = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
        self.assertIn("onMarkAllRead: { model.markAllRead() }", ios)
        self.assertIn("canMarkAllRead: model.hasAnyUnread", ios)
        self.assertIn("markAllRead: true", ios)
        menu = between(ios, "Menu {", "} label: {\n                    // A bare glyph")
        self.assertNotIn("Mark all as read", menu, "must not duplicate the old + menu verb")
        self.assertIn("Mark all as read", read("Sources", "DuneUI", "WaitingBotsInbox.swift"))


class O06EditAndResend(unittest.TestCase):
    def test_callback_is_wired_not_only_declared(self) -> None:
        row = read("Apps", "DuneMobile", "Chat", "ChatRowView.swift")
        self.assertIn('actionRow("Edit and resend", systemImage: "square.and.pencil")', row)
        self.assertIn("let onEditAndResend", row)
        screen = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
        self.assertIn("onEditAndResend: { entry in", screen)
        self.assertIn("guard entry.rowID != nil, model.selectedSessionID != nil,", screen)
        self.assertIn("editText = entry.text", screen)
        self.assertIn("openRoute(.edit)", screen)
        self.assertIn("case .edit:", screen)
        edit = between(screen, "private var editAndResendSheet: some View", "private func applyEditedText()")
        self.assertIn("The original message stays in this conversation.", edit)
        self.assertIn("Use in composer", edit)
        self.assertIn("Replace draft", between(screen, 'confirmationDialog("Replace your current draft?"', "message:"))
        self.assertIn("model.draft = text", screen)
        self.assertIn("guard target == currentIdentity, target.botID == bot.id,", screen)
        self.assertNotIn("prompt.submit", edit, "edit must not silently append a duplicate turn")


class G01CanonicalIdentity(unittest.TestCase):
    def test_routes_observe_origin_not_display_label(self) -> None:
        env = read("Apps", "DuneMobile", "App", "AppEnvironment.swift")
        self.assertIn("var hostOrigin: String {\n        store.host?.baseURL.absoluteString ?? \"\"\n    }", env)
        ios = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
        self.assertIn(".onChange(of: app.hostOrigin)", ios)
        self.assertNotIn(".onChange(of: app.hostLabel)", ios)
        conversation = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
        self.assertIn(".onChange(of: app.hostOrigin)", conversation)
        self.assertNotIn(".onChange(of: app.store.host)", conversation)
        self.assertIn("renameIdentity = currentIdentity", conversation)

    def test_rename_and_attachments_are_validated_against_captured_identity(self) -> None:
        model = read("Sources", "DuneAppKit", "AppModel.swift")
        rename = between(model, "public func renameConversation(", "public func setConversationHidden")
        self.assertIn("expecting expectedBot: String? = nil", rename)
        self.assertIn("session expectedSession: SessionID? = nil", rename)
        self.assertIn("if let expectedBot, expectedBot != bot { return false }", rename)
        self.assertIn("if let expectedSession, expectedSession != selectedSessionID { return false }", rename)
        self.assertIn("guard epoch == navigationEpoch, ownerEpoch == botEpoch, ownerCache == cacheGeneration,", rename)
        self.assertIn("bot == selectedBotID else { return false }", rename)
        self.assertIn("return true", rename)
        self.assertIn("return false", rename)

        screen = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
        self.assertIn("private struct RouteIdentity: Equatable", screen)
        self.assertIn("let origin: String", screen)
        self.assertIn("attachmentIdentity = currentIdentity", screen)
        self.assertIn("guard sourceIdentity == currentIdentity else { return }", screen)
        self.assertIn("await model.renameConversation(", screen)
        self.assertIn("expecting: target.botID,", screen)
        self.assertIn("session: target.sessionID)", screen)
        reset = between(screen, "private func resetConversation(presenting presented: RouteIdentity? = nil) async {", "// Clears this bot's stored id")
        self.assertIn("let target = presented ?? currentIdentity", reset)
        self.assertIn("resetIdentity = currentIdentity", screen)
        self.assertIn("now.origin == target.origin, now.botID == bot.id", reset)


class G02MobileFind(unittest.TestCase):
    def test_clear_query_keeps_search_open_and_restores_focus(self) -> None:
        screen = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
        buttons = between(screen, "private func searchActionButtons", "private func moveSearch")
        self.assertIn("if ConversationSearch.isActive(searchText) {", buttons)
        self.assertIn("searchText = \"\"", buttons)
        self.assertIn("searchIndex = 0", buttons)
        self.assertIn("searchFocused = true", buttons)
        self.assertIn('.accessibilityLabel("Clear search")', buttons)
        self.assertIn('.accessibilityIdentifier("conversationSearchClear")', buttons)
        self.assertNotIn("isSearching = false", between(buttons, "Clear search", "Previous search result"))

    def test_tool_run_find_targets_the_selected_member_not_the_parent_row(self) -> None:
        screen = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
        body = between(screen, "private func scrollToSearchResult()", "private var transcriptScroll")
        self.assertIn("ToolCardLayout.memberCenterOffset", body)
        self.assertIn("chatExpansions.expandedTools.insert(id)", body)
        self.assertIn("scrollController.scrollTo(id: id, anchor: .center, animated: true,", body)
        self.assertIn("memberCenterFromTop: memberCenter", body)
        # S05: wait for the table's real layout commit and re-check the visit/query token; one
        # Task.yield() did not prove the expanded row height had landed.
        self.assertIn("scrollController.committedHeight(containing: targetRunID)", body)
        self.assertIn("token == searchScrollToken", body)
        self.assertNotIn("DispatchQueue.main.async", body)
        controller = read("Apps", "DuneMobile", "Chat", "ChatTranscriptController.swift")
        self.assertIn("let focusY = rect.maxY - (memberCenterFromTop ?? rect.height / 2)", controller)
        self.assertIn("func scrollTo(id: String, anchor: ChatTableAnchor, animated: Bool,\n                  memberCenterFromTop: CGFloat? = nil)", controller)
        rows = read("Apps", "DuneMobile", "Chat", "ChatRowModel.swift")
        self.assertIn("static func memberCenterOffset(run: ToolRun, entryID: String, width: CGFloat) -> CGFloat?", rows)
        self.assertIn("enum ToolCardLayout", rows)


class G03SettingsScopedSummaries(unittest.TestCase):
    def test_storage_detail_loads_usage_and_distinguishes_unmeasured_zero(self) -> None:
        settings = read("Apps", "DuneMobile", "Views", "SettingsScreen.swift")
        self.assertIn('SettingsDetail(title: "Storage") { storageSection }\n                        .task { await model.loadCacheState() }', settings)
        self.assertIn('Text(model.cacheUsageMeasured ? CacheFormat.size(model.cacheUsage.totalBytes) : "—")', settings)
        self.assertIn("Storage usage not measured yet", settings)
        root = between(settings, "    var body: some View {", "    private var connectionSection")
        self.assertIn(".task { await model.loadCacheState() }", root)
        self.assertNotIn("await model.refreshHarnesses()", root,
                         "cold Settings root must not sweep the harness board")
        # The storage measurement is attached to the Storage destination, not fired at the root:
        # the guard in test_settings_navigation.py covers root-level modifiers between listStyle/sheet.
        self.assertEqual(settings.count(".task { await model.loadCacheState() }"), 1)

    def test_cache_state_is_single_flight_and_host_safe(self) -> None:
        model = read("Sources", "DuneAppKit", "AppModel.swift")
        load = between(model, "public func loadCacheState(force: Bool = false) async", "public func pointCache")
        self.assertIn("guard cacheStateLoadingStore != storeID else { return }", load)
        self.assertIn("if !force, cacheUsageMeasured", load)
        self.assertIn("guard diskCache === cache, generation == cacheGeneration else { return }", load)
        self.assertIn("cacheUsageMeasured = true", load)
        point = between(model, "public func pointCache(at host: String", "public func nameHost")
        self.assertIn("cacheUsageMeasured = false", point)
        self.assertIn("harnessBoardMeasured = false", point)

    def test_runtime_update_badge_requires_an_authoritative_board(self) -> None:
        settings = read("Apps", "DuneMobile", "Views", "SettingsScreen.swift")
        self.assertIn("if model.harnessBoardMeasured,", settings)
        self.assertIn("model.harnessBoard.contains(where: { $0.hasUpdate })", settings)
        model = read("Sources", "DuneAppKit", "AppModel.swift")
        refresh = between(model, "guard let botEvents else {", "// What one driver's row is doing")
        self.assertIn("harnessBoardMeasured = true", refresh)
        self.assertIn("harnessBoardMeasured = false", refresh)


class G04MacUiSuiteCoverage(unittest.TestCase):
    def test_every_conversation_ui_test_is_selected_in_ci(self) -> None:
        workflow = read(".github", "workflows", "ci.yml")
        suite = read("Tests", "DuneMacUITests", "DuneMacConversationUITests.swift")
        names = re.findall(r"func (test[A-Za-z0-9_]+)\(\)", suite)
        self.assertGreaterEqual(len(names), 13)
        for name in names:
            self.assertIn(f"DuneMacConversationUITests/{name}", workflow,
                          f"{name} exists but CI does not run it")
        self.assertIn("launchctl bootout", workflow)
        self.assertIn("-parallel-testing-enabled NO", workflow)
        self.assertNotIn("continue-on-error", between(workflow, "Test macOS transcript and search UI", "Export XCTest screenshot attachments"))


if __name__ == "__main__":
    unittest.main()
