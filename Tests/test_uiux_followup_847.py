"""Contracts for the build-847 UI/UX follow-up batch.

These are source-level guards: they pin the behaviour that native Swift and UI tests then
exercise on the Mac runner. A passing assertion here never substitutes for a native build.
"""

from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]


def read(*parts: str) -> str:
    return ROOT.joinpath(*parts).read_text(encoding="utf-8")


def between(source: str, start: str, end: str) -> str:
    return source.split(start, 1)[1].split(end, 1)[0]


PHONE_CONVERSATION = read("Apps", "DuneMobile", "Views", "ConversationScreen.swift")
PHONE_DRAWER = read("Apps", "DuneMobile", "Views", "ConversationDrawer.swift")
PHONE_SETTINGS = read("Apps", "DuneMobile", "Views", "SettingsScreen.swift")
PHONE_ROSTER = read("Apps", "DuneMobile", "Views", "BotListScreen.swift")
PHONE_TOOLS = read("Apps", "DuneMobile", "Views", "BotToolsSheet.swift")
MAC_SIDEBAR = read("Apps", "DuneMac", "Sidebar", "SidebarBotList.swift")
MAC_BAR = read("Apps", "DuneMac", "Sidebar", "BotSidebarView.swift")
MAC_TRANSCRIPT = read("Apps", "DuneMac", "Conversation", "TranscriptScroll.swift")
COMPOSER = read("Sources", "DuneUI", "Composer.swift")
ROW = read("Sources", "DuneUI", "ComposerSessionRow.swift")
PILL = read("Sources", "DuneUI", "ComposerModelPill.swift")
SHEETS = read("Sources", "DuneUI", "SheetLanguage.swift")
NOTES = read("Sources", "DuneUI", "BotNotesSheet.swift")
SOUL = read("Sources", "DuneUI", "BotAdminViews.swift")
MEMORY = read("Sources", "DuneUI", "BotMemoryEditor.swift")


class F02DynamicTypeAndNarrowLayout(unittest.TestCase):
    def test_mobile_search_bar_stacks_at_accessibility_sizes(self) -> None:
        body = between(PHONE_CONVERSATION, "private func searchBarContent", "private var searchGlyph")
        self.assertIn("dynamicTypeSize.isAccessibilitySize", body)
        self.assertIn("VStack(alignment: .leading, spacing: 2)", body)
        self.assertIn("searchField(minWidth: 120)", body)
        self.assertIn("searchActionButtons(found)", body)
        self.assertIn("Geometry.touchTarget", PHONE_CONVERSATION)
        self.assertIn("lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)", PHONE_CONVERSATION)

    def test_drawer_title_and_rows_wrap_instead_of_shrinking(self) -> None:
        self.assertIn('Text(title)', PHONE_DRAWER)
        title = between(PHONE_DRAWER, "Text(title)", "Spacer(minLength: 8)")
        self.assertIn("lineLimit(dynamicTypeSize.isAccessibilitySize ? 2 : 1)", title)
        self.assertIn("fixedSize(horizontal: false, vertical: dynamicTypeSize.isAccessibilitySize)", title)
        self.assertNotIn("minimumScaleFactor", PHONE_DRAWER)

    def test_gauge_scales_with_caption_text_and_has_no_shrinking_cap(self) -> None:
        self.assertIn("@ScaledMetric(relativeTo: .caption) private var gaugeWidth: CGFloat = 68", ROW)
        self.assertIn(".frame(width: gaugeWidth, alignment: .trailing)", ROW)
        self.assertNotIn(".minimumScaleFactor", ROW)

    def test_composer_voice_hint_and_delivery_notice_can_wrap(self) -> None:
        self.assertIn("lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 2)", COMPOSER)
        self.assertIn(".fixedSize(horizontal: false, vertical: true)", COMPOSER)
        self.assertIn("lineLimit(dynamicTypeSize.isAccessibilitySize ? 3 : 1)", PHONE_CONVERSATION)


class F03ModalFocusGestureSafety(unittest.TestCase):
    def test_unsaved_editors_block_dismissal_only_while_dirty(self) -> None:
        for name, source in (("notes", NOTES), ("soul", SOUL), ("memory", MEMORY)):
            self.assertIn(".interactiveDismissDisabled(", source, name)
            self.assertIn("confirmationDialog(", source, name)
            self.assertIn("Discard changes", source, name)
            self.assertIn("Keep editing", source, name)
        # Notes blocks only on unsaved work, not a read-only view.
        self.assertIn(".interactiveDismissDisabled(isDirty || isSaving)", NOTES)
        self.assertIn(".interactiveDismissDisabled(dirty || saving)", SOUL)
        self.assertIn(".interactiveDismissDisabled(isDirty || isSaving)", MEMORY)
        # Done/Cancel paths ask before discarding.
        self.assertIn("private func requestClose()", NOTES)
        self.assertIn("if isDirty { confirmDiscard = true } else { dismiss() }", NOTES)
        self.assertIn("private func requestClose()", SOUL)
        self.assertIn("private func requestClose()", MEMORY)

    def test_new_skill_and_mcp_forms_disable_custom_swipe_while_dirty(self) -> None:
        self.assertIn("func duneSwipeToDismiss(enabled: Bool = true)", SHEETS)
        self.assertIn("private let isEnabled: Bool", SHEETS)
        self.assertIn("guard isEnabled else { return }", SHEETS)
        self.assertIn("private var hasDraft: Bool", PHONE_TOOLS)
        self.assertGreaterEqual(PHONE_TOOLS.count(".duneSwipeToDismiss(enabled: !hasDraft && !isSaving)"), 2)
        self.assertGreaterEqual(PHONE_TOOLS.count(".interactiveDismissDisabled(hasDraft || isSaving)"), 2)

    def test_conversation_sheets_rebind_when_the_bot_changes(self) -> None:
        self.assertIn("private var renameDirty: Bool { renameDraft != renameOriginal }", PHONE_CONVERSATION)
        self.assertIn(".interactiveDismissDisabled(renameDirty)", PHONE_CONVERSATION)
        self.assertIn("renameOriginal = original", PHONE_CONVERSATION)
        self.assertIn(".onChange(of: bot.id)", PHONE_CONVERSATION)
        body = between(PHONE_CONVERSATION, ".onChange(of: bot.id)", "confirmationDialog")
        self.assertIn("route = nil", body)
        self.assertIn("attachmentSource = nil", body)
        self.assertIn("showComputer = false", body)

    def test_roster_dismisses_sheets_for_deleted_bots_and_host_switches(self) -> None:
        self.assertIn("private var routeBotID: String?", PHONE_ROSTER)
        self.assertIn("private func validateRouteAgainstCurrentState()", PHONE_ROSTER)
        self.assertIn("model.bots.contains(where: { $0.id == id })", PHONE_ROSTER)
        self.assertIn(".onChange(of: model.bots.map(\\.id))", PHONE_ROSTER)
        self.assertIn(".onChange(of: app.hostOrigin)", PHONE_ROSTER)

    def test_mac_search_field_keeps_escape_exit(self) -> None:
        self.assertIn(".onExitCommand { closeSearch() }", MAC_TRANSCRIPT)
        self.assertIn("onEscape: { closeSearch() }", MAC_BAR)

    def test_alert_guard_fails_closed_and_its_predicate_runs_in_ci(self) -> None:
        tests = read("Tests", "DuneMacUITests", "DuneMacConversationUITests.swift")
        self.assertIn("window server list unavailable; cannot verify", tests)
        self.assertIn("enum FixtureWindowGuard", tests)
        self.assertIn("func testFixtureWindowGuardDistinguishesPermissionDialogFromNotificationBanner", tests)
        workflow = read(".github", "workflows", "ci.yml")
        self.assertIn("testFixtureWindowGuardDistinguishesPermissionDialogFromNotificationBanner", workflow,
                      "the negative alert-detection test must run on the Mac runner")
        self.assertIn("launchctl bootout", workflow,
                      "the macOS 26 icon-services crash-loop must be neutralized before XCUITest")


class F04ReadingSurfaceAndFind(unittest.TestCase):
    def test_mobile_search_opens_a_matching_folded_tool_run(self) -> None:
        body = between(PHONE_CONVERSATION, "private func scrollToSearchResult()", "private var transcriptScroll")
        self.assertIn("if case .toolRun(let run) = row", body)
        self.assertIn("chatExpansions.expandedToolRuns.insert(run.id)", body)
        self.assertIn("committedHeight(containing: targetRunID)", body)
        self.assertIn("memberCenterFromTop: memberCenter", body)
        self.assertIn("ToolCardLayout.memberCenterOffset", body)

    def test_both_search_implementations_share_one_matcher(self) -> None:
        self.assertIn("ConversationSearch.ids(matching: searchText", PHONE_CONVERSATION)
        self.assertIn("ConversationSearch.ids(matching: search.query", MAC_TRANSCRIPT)
        self.assertIn("ConversationSearch.accessibleStatus", PHONE_CONVERSATION)
        self.assertIn("ConversationSearch.accessibleStatus", MAC_TRANSCRIPT)

    def test_mac_transcript_clears_floating_header_and_composer(self) -> None:
        self.assertIn(".padding(.top, Geometry.chatHeaderPill + 20)", MAC_TRANSCRIPT)
        self.assertIn(".padding(.bottom, 10 + bottomInset)", MAC_TRANSCRIPT)


class F05RosterHierarchy(unittest.TestCase):
    def test_phone_empty_states_offer_the_way_out(self) -> None:
        self.assertIn('accessibilityIdentifier("roster.clearSearch")', PHONE_ROSTER)
        self.assertIn('accessibilityIdentifier("roster.showHiddenBots")', PHONE_ROSTER)
        self.assertIn("query = \"\"", PHONE_ROSTER)
        self.assertIn("showHidden = true", PHONE_ROSTER)

    def test_mac_empty_states_offer_the_way_out(self) -> None:
        self.assertIn("var onClearQuery: (() -> Void)? = nil", MAC_SIDEBAR)
        self.assertIn('accessibilityIdentifier("roster.clearSearch")', MAC_SIDEBAR)
        self.assertIn('accessibilityIdentifier("roster.showHiddenBots")', MAC_SIDEBAR)
        self.assertIn("showsHiddenBots = true", MAC_SIDEBAR)
        self.assertIn("onClearQuery: { searchQuery = \"\" }", MAC_BAR)

    def test_fixture_matrix_has_a_long_title_bot(self) -> None:
        fixture = read("Apps", "DuneMac", "Testing", "PreviewFixture.swift")
        self.assertIn('Archivist of the Long-Term Records', fixture)


class F06SettingsInformationArchitecture(unittest.TestCase):
    def test_root_is_an_index_and_detail_loads_live_on_destinations(self) -> None:
        body = between(PHONE_SETTINGS, "    var body: some View {", ".listStyle(.insetGrouped)")
        self.assertIn("private struct SettingsDetail", PHONE_SETTINGS)
        for label in ("Connection & saved hosts", "Agent runtime sign-ins", "Paired devices",
                      "Chat", "Voice", "Bots & backup", "Approvals", "Scheduled jobs",
                      "Appearance", "Notifications", "Storage & cache", "Diagnostics",
                      "Updates", "About"):
            self.assertIn(f'"{label}"', body, label)
        self.assertIn("SettingsDetail(title: \"Chat\") { chatSection }", body)
        self.assertIn(".task { await loadReasoning() }", body)
        self.assertIn(".task { await loadVoice() }", body)
        self.assertIn(".task { await loadApprovals() }", body)
        self.assertIn(".task { await model.loadBotDefaults() }", body)
        root = PHONE_SETTINGS[PHONE_SETTINGS.index(".listStyle(.insetGrouped)"):]
        root = root[:root.index(".sheet(isPresented: $showLog)")]
        self.assertNotIn(".task", root)
        # Dedicated screens still own their own loading.
        self.assertIn("DevicesScreen()", body)
        self.assertNotIn("devicesSection\n", body)


class F07ComposerConnectionState(unittest.TestCase):
    def test_unknown_context_is_not_rendered_as_measured_zero(self) -> None:
        self.assertIn("guard let used else { return nil }", PILL)
        self.assertIn('public static let unknownCount = "—"', PILL)
        self.assertIn("SessionLine.context(used: used, limit: limit) ?? SessionLine.unknownCount", ROW)
        self.assertIn('"Context usage not reported"', ROW)
        self.assertIn("an empty conversation", ROW)

    def test_attachment_strip_shows_overflow_and_44pt_remove(self) -> None:
        strip = between(PHONE_CONVERSATION, "private var pendingAttachmentsBar", "private func sendErrorBar")
        self.assertIn("ScrollView(.horizontal, showsIndicators: true)", strip)
        self.assertIn("Geometry.touchTarget, height: Geometry.touchTarget", strip)
        self.assertIn('accessibilityLabel("Pending attachments")', strip)

    def test_error_and_delivery_text_grows_with_accessibility_size(self) -> None:
        for name in ("sendErrorBar", "openFailureBar"):
            body = between(PHONE_CONVERSATION, f"private func {name}", "private func" if name == "sendErrorBar" else "// MARK: Endless session")
            self.assertIn("dynamicTypeSize.isAccessibilitySize ? 4 : 2", body, name)
            self.assertIn(".fixedSize(horizontal: false, vertical: true)", body, name)

    def test_connection_banner_never_promises_queueing(self) -> None:
        banner = read("Sources", "DuneUI", "ConnectionBanner.swift").lower()
        for promise in ("will send", "queued", "your message will"):
            self.assertNotIn(promise, banner)


class F08ThemeAndWebContracts(unittest.TestCase):
    def test_theme_contrast_suite_covers_shipped_themes_and_status(self) -> None:
        source = read("Tests", "DuneUITests", "ThemeContrastTests.swift")
        self.assertIn("ThemeCatalog.all", source)
        self.assertIn("7.0", source)
        self.assertIn("4.5", source)
        self.assertIn("textDim", source)
        self.assertIn("accent", source)

    def test_glass_has_reduced_transparency_and_high_contrast_fallback(self) -> None:
        glass = read("Sources", "DuneUI", "LiquidGlass.swift")
        self.assertIn("accessibilityReduceTransparency", glass)
        self.assertIn("colorSchemeContrast", glass)

    def test_web_pin_and_search_rules_survive_narrow_touch_layouts(self) -> None:
        css = read("duned", "assets", "web", "app.css")
        self.assertIn("@media (hover: none)", css)
        self.assertIn(".pin-btn", css)
        self.assertIn(".search-form input[type=\"search\"]:focus-visible", css)
        self.assertIn("@media (max-width: 480px)", css)


if __name__ == "__main__":
    unittest.main()
