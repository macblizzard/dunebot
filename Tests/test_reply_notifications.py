"""Reply notifications: one decision, two deliveries, and a badge that tells the truth.

The decision is `ReplyNotificationPolicy`'s and the model asks it once. Each platform then only
delivers: `UNUserNotificationCenter` on macOS and iOS, a Dock tile on the Mac, an icon badge on
both. Nothing here can be unit-tested on Linux — the shells are app targets — so the wiring is
pinned from source, the way the other cross-platform guards are.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
POLICY = (ROOT / "Sources" / "DuneAppKit" / "ReplyNotifications.swift").read_text(encoding="utf-8")
MAC_NOTIFIER = (ROOT / "Apps" / "DuneMac" / "Support" / "ReplyNotifier.swift").read_text(encoding="utf-8")
MAC_ROOT = (ROOT / "Apps" / "DuneMac" / "Workspace" / "WorkspaceRoot.swift").read_text(encoding="utf-8")
MAC_SETTINGS = (ROOT / "Apps" / "DuneMac" / "Views" / "NotificationsSettingsTab.swift").read_text(encoding="utf-8")
IOS_NOTIFIER = (ROOT / "Apps" / "DuneMobile" / "App" / "ReplyNotifications.swift").read_text(encoding="utf-8")
IOS_APP = (ROOT / "Apps" / "DuneMobile" / "DuneMobileApp.swift").read_text(encoding="utf-8")
IOS_ENV = (ROOT / "Apps" / "DuneMobile" / "App" / "AppEnvironment.swift").read_text(encoding="utf-8")
IOS_SETTINGS = (ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift").read_text(encoding="utf-8")
PROJECT = (ROOT / "project.yml").read_text(encoding="utf-8")


class TheDecisionLivesInOnePlace(unittest.TestCase):
    def test_the_model_asks_the_policy(self) -> None:
        body = MODEL.split("private func raiseReplyNotification", 1)[1].split("\n    }", 1)[0]
        self.assertIn("ReplyNotificationPolicy.shouldDeliver", body)

    def test_neither_shell_decides_for_itself(self) -> None:
        # A shell that filters on its own is how the two apps start disagreeing about the same
        # reply; both must be delivery-only.
        for name, source in (("macOS", MAC_NOTIFIER), ("iOS", IOS_NOTIFIER)):
            self.assertNotIn("shouldDeliver", source,
                             f"{name} decided whether to notify instead of asking the policy")

    def test_the_bot_on_screen_is_excluded(self) -> None:
        self.assertIn("guard botID != visibleBotID else { markRead(botID, at: date); return }", MODEL)
        self.assertIn("guard botID != visibleBotID else { return false }", POLICY)

    def test_a_reply_is_announced_once(self) -> None:
        # The same message arrives through the previews sweep and, for the open session, a
        # completion: two doors, one banner.
        self.assertIn("notifiedIdentities", MODEL)
        self.assertIn("guard !notifiedIdentities.contains(note.identity) else { return }", MODEL)

    def test_the_badge_counts_bots_and_rooms(self) -> None:
        self.assertIn("ReplyNotificationPolicy.badge(unread: unreadCounts, rooms: roomUnreadCounts)",
                      MODEL)
        self.assertIn("let rooms = rooms.values.reduce(0)", POLICY)

    def test_only_the_model_polls_for_other_bots_replies(self) -> None:
        # `AppModel` owns the clock. A view that keeps its own preview sweep (the conversation
        # screen did, to keep its rooms badge fresh) doubles the poll rate for as long as a chat is
        # open — invisible in tests, a battery line item on a phone.
        conversation = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text()
        self.assertNotIn("loadBotPreviews", conversation)
        self.assertIn("refreshRooms()", conversation)

    def test_a_clock_sweeps_while_the_window_sits_in_one_chat(self) -> None:
        # Without this the model only looked at the host when the list appeared, so nine bots
        # replying under one open conversation raised nothing at all.
        self.assertIn("public static let unreadSweepInterval", MODEL)
        sweep = MODEL.split("public func startUnreadSweep()", 1)[1].split("\n    }", 1)[0]
        self.assertIn("loadBotPreviews()", sweep)
        # A host that is not answering must not be polled. HTTP is the whole connection now: there
        # is no second channel whose state could be a frame behind.
        self.assertIn("if self.hostReachable {", sweep,
                      "an unreachable host must not be polled")
        self.assertIn("await self.refreshHarnessRoster()", sweep)
        # Started by the one door into the wire (a start that no longer wraps every step in one
        # `do` — the host's HTTP answer opens it), and stopped with it.
        start = MODEL.split("private func performStart() async {", 1)[1].split("\n    }", 1)[0]
        self.assertIn("startUnreadSweep()", start)
        self.assertIn("unreadSweepTask?.cancel()", MODEL)


class TheMacDelivers(unittest.TestCase):
    def test_banners_are_posted_not_swallowed(self) -> None:
        self.assertIn("UNUserNotificationCenter.current()", MAC_NOTIFIER)
        self.assertIn("completionHandler([.banner, .list, .sound])", MAC_NOTIFIER,
                      "a frontmost app must still show the banner: the reply is in another chat")

    def test_the_dock_tile_carries_the_count(self) -> None:
        self.assertIn("NSApp.dockTile.badgeLabel = count > 0 ? \"\\(count)\" : nil", MAC_NOTIFIER)

    def test_a_tap_opens_that_bot(self) -> None:
        self.assertIn("onGraphite", MAC_NOTIFIER)
        self.assertIn("ReplyNotifier.shared.onGraphite = { botID in store.selectBot(botID) }", MAC_ROOT)

    def test_the_shell_keeps_the_badge_current(self) -> None:
        self.assertIn(".onChange(of: store.model.badgeCount) { _, count in", MAC_ROOT)
        self.assertIn("ReplyNotifier.shared.updateBadge(count)", MAC_ROOT)

    def test_settings_reports_a_denied_permission(self) -> None:
        self.assertIn("x-apple.systempreferences:com.apple.Notifications-Settings.extension",
                      MAC_SETTINGS)
        self.assertIn("Turned off in System Settings", MAC_SETTINGS)


class ThePhoneDelivers(unittest.TestCase):
    def test_the_phone_shows_a_notice_over_the_app(self) -> None:
        # It used to drop the foreground case, on the theory that the row's badge was enough. It is
        # not: the model has already refused the bot whose transcript is on screen, so a notice for
        # *another* bot is exactly what the feature is for. An active app now shows the in-app
        # capsule (no system banner over the chat); a suspended app still gets the local banner.
        body = IOS_NOTIFIER.split("func post(_ note: ReplyNotification)", 1)[1].split("\n    }", 1)[0]
        self.assertNotIn("applicationState != .active", body,
                         "the policy decides; the shell only delivers")
        self.assertIn("if UIApplication.shared.applicationState == .active {", body)
        self.assertIn("showPeek(note)", body)
        self.assertIn("completionHandler([.banner, .list, .sound])", IOS_NOTIFIER,
                      "a suspended app still draws the system banner")

    def test_the_row_keeps_both_indicators(self) -> None:
        # The maintainer's instruction, twice: the breathing beacon at the row's trailing edge says
        # *something* arrived, and the numeric capsule on the avatar says *how much*. A restyle
        # replaced both with one static dot ("the count lives in the app badge"), which the user
        # cannot read with the app open — reported 2026-11-14 as "no unread count badges".
        row = (ROOT / "Apps/DuneMobile/Views/BotListScreen.swift").read_text(encoding="utf-8")
        self.assertIn("UnreadBadge(count: model.unreadCount(bot.id)", row)
        self.assertIn("UnreadBeacon(diameter: 8)", row)
        # Same rule on the Mac's roster: one instruction, two shells, or the apps drift.
        mac = (ROOT / "Apps/DuneMac/Sidebar/SidebarBotList.swift").read_text(encoding="utf-8")
        self.assertIn("UnreadBadge(count: model.unreadCount(bot.id)", mac)
        self.assertIn("UnreadBeacon(diameter: 7)", mac)

    def test_a_stale_answer_cannot_zero_the_count(self) -> None:
        # The counts arrive as a snapshot and used to be applied wholesale by whichever response
        # landed last. The list opens four or five reads inside three seconds (list appear, refresh,
        # foreground, turn finished, the sweep), so a snapshot taken before a reply could land after
        # one taken after it — banner standing, count gone until the next sweep. Reported
        # 2026-11-14: "the unread badge showed up a little late".
        self.assertIn("previewsRequestID += 1", MODEL)
        self.assertIn("if let feed, requestID >= previewsAppliedID {", MODEL)
        self.assertIn("previewsAppliedID = requestID", MODEL)

    def test_a_failed_read_is_not_a_count_of_zero(self) -> None:
        # Replacing the map with the feed's meant one dropped request emptied every badge on the
        # list. `nil` has to mean "could not ask" and leave the last answer standing.
        self.assertIn("var feed: BotPreviewFeed?", MODEL)
        self.assertIn('noteRefreshFailure("bots.previews", error: error, category: "sessions")', MODEL)
        self.assertNotIn("?? BotPreviewFeed()", MODEL)

    def test_the_badge_never_waits_for_a_sweep_after_the_banner(self) -> None:
        # The banner is guarded by `lastRead`, which only moves forward, so it was reliable; the
        # count is a snapshot and was not. The model now puts a floor under the number the moment it
        # knows the host wrote after the mark — 1 is a lower bound, not a guess, and the next read
        # replaces it with the host's exact count.
        self.assertIn("if (unreadCounts[botID] ?? 0) == 0 { unreadCounts[botID] = 1 }", MODEL)

    def test_one_sweep_at_a_time(self) -> None:
        self.assertIn("if previewsInFlight && !force { return }", MODEL)
        self.assertIn("if previewsInFlightToken == flightToken {", MODEL)
        self.assertIn("previewsInFlightToken = flightToken", MODEL)

    def test_a_mark_is_written_from_the_hosts_clock(self) -> None:
        # Every comparison is against host timestamps, so a mark written from a phone whose clock
        # runs fast sits in the host's future — and that bot never lights again. Both doors that
        # mark a bot read use the host's newest message for it.
        self.assertNotIn("markRead(botID, at: hostActivityStamp(botID) ?? Date())", MODEL)
        self.assertIn("if let stamp = hostActivityStamp(botID)", MODEL)
        self.assertIn("markRead(botID, at: stamp)", MODEL)
        self.assertIn("if let stamp = hostActivityStamp(id)", MODEL)
        self.assertIn("pendingClearBots.insert(id)", MODEL)

    def test_the_icon_badge_is_set(self) -> None:
        self.assertIn("setBadgeCount", IOS_NOTIFIER)

    def test_the_background_refresh_is_registered_before_launch_returns(self) -> None:
        self.assertIn("ReplyBackgroundRefresh.register()", IOS_APP)
        init = IOS_APP.split("struct DuneMobileApp: App {", 1)[1].split("var body", 1)[0]
        self.assertIn("ReplyBackgroundRefresh.register()", init,
                      "registration after launch is refused, and the app never wakes")

    def test_the_registered_identifier_is_the_one_the_bundle_permits(self) -> None:
        identifier = re.search(r'taskIdentifier = "([^"]+)"', IOS_NOTIFIER)
        assert identifier is not None, "the refresh no longer names a task identifier"
        self.assertTrue(f"- {identifier.group(1)}" in PROJECT,
                        "iOS silently refuses a request for an identifier the bundle does not list")
        self.assertIn("UIBackgroundModes:", PROJECT)
        self.assertIn("- fetch", PROJECT)

    def test_only_the_announced_marks_are_written_by_the_refresh(self) -> None:
        # Writing `lastRead` from a background refresh would mark messages read that nobody read.
        self.assertIn("dunebot.notified.", IOS_NOTIFIER)
        self.assertIn("persistNotified", IOS_NOTIFIER)
        self.assertNotIn('set(marks, forKey: "dunebot.lastRead.', IOS_NOTIFIER)

    def test_the_sink_and_the_tap_are_wired(self) -> None:
        self.assertIn("model.replyNotificationSink = { note in", IOS_ENV)
        self.assertIn("botToOpenRequest", IOS_ENV)
        self.assertIn("path.append(bot)", IOS_APP)

    def test_settings_offers_the_system_door(self) -> None:
        self.assertIn("UIApplication.openSettingsURLString", IOS_SETTINGS)


class BothSwitchesComeFromTheModel(unittest.TestCase):
    def test_the_platform_toggle_is_stored_not_view_local(self) -> None:
        self.assertIn("func setReplyNotifications(enabled:", MODEL)
        self.assertIn("model.setReplyNotifications(enabled: $0)", MAC_SETTINGS)
        self.assertIn("model.setReplyNotifications(enabled: $0)", IOS_SETTINGS,
                      "a toggle stored per view would let the two apps disagree")

    def test_a_quieted_bot_is_honoured_on_both(self) -> None:
        self.assertIn("toggleNotificationMute", MODEL)
        self.assertIn("toggleNotificationMute", MAC_SETTINGS)
        self.assertIn("toggleNotificationMute", IOS_SETTINGS + IOS_SETTINGS)


if __name__ == "__main__":
    unittest.main()
