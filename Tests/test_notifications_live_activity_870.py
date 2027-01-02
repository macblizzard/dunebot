from __future__ import annotations
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

def read(*p: str) -> str:
    return ROOT.joinpath(*p).read_text(encoding="utf-8")

MODEL = read("Sources", "DuneAppKit", "AppModel.swift")
POLICY = read("Sources", "DuneAppKit", "ReplyNotifications.swift")
PREVIEW = read("Sources", "DuneKit", "NotificationPreview.swift")
NOTIFIER = read("Apps", "DuneMobile", "App", "ReplyNotifications.swift")
ENV = read("Apps", "DuneMobile", "App", "AppEnvironment.swift")
APP = read("Apps", "DuneMobile", "DuneMobileApp.swift")
COORD = read("Apps", "DuneMobile", "Views", "LiveActivityCoordinator.swift")
ATTRS = read("Apps", "DuneLiveActivity", "DuneTurnAttributes.swift")
WIDGET = read("Apps", "DuneLiveActivity", "DuneTurnLiveActivity.swift")
PUSH = read("duned", "src", "push.rs")


class ReadableNotificationPreview(unittest.TestCase):
    def test_shared_contract_is_markdown_readable_bounded_and_honest(self) -> None:
        for token in ("public enum NotificationPreview", "public static let limit = 1200",
                      "public static let noReplyFallback = \"Task finished without a text reply.\"",
                      "public static func markdownToText", "public static func replyBody",
                      "attachmentNames", "failureReason", "return readable"):
            self.assertIn(token, PREVIEW)
        self.assertIn("public static let bodyLimit = NotificationPreview.limit", POLICY)
        self.assertIn("NotificationPreview.replyBody(raw: raw, fallback: fallback)", POLICY)
        self.assertIn("NotificationPreview.replyBody(raw: raw,\n                                      failureReason: failureReason,", POLICY)

    def test_host_bark_uses_the_same_readable_bounded_contract(self) -> None:
        for token in ("const MAX_BODY_CHARS: usize = 1200;", "const REPLY_LEVEL: &str = \"active\";",
                      "const NO_REPLY_FALLBACK: &str", "fn plain(raw: &str) -> String",
                      "fn inline_plain", "Attachment: ", "is_table_divider", "in_fence"):
            self.assertIn(token, PUSH)
        self.assertNotIn('"level": "timeSensitive"', PUSH)
        self.assertIn("REPLY_LEVEL).await", PUSH)


class CompletionNotificationPolicy(unittest.TestCase):
    def test_active_exact_conversation_only_suppresses_not_selected_background(self) -> None:
        self.assertIn("appActive: Bool = true", POLICY)
        self.assertIn("if appActive, botID == visibleBotID { return false }", POLICY)
        self.assertIn("public static func shouldDeliverRoom", POLICY)
        self.assertIn("let activelyReading = isAppActive && botID == visibleBotID", MODEL)
        self.assertIn("guard !activelyReading else { markRead(botID, at: date); return }", MODEL)
        self.assertIn("public var isAppActive: Bool = true", MODEL)
        self.assertIn("public func setAppActive(_ active: Bool)", MODEL)
        self.assertIn("app.model.setAppActive(phase == .active)", APP)

    def test_turn_completion_notifies_once_with_actual_reply_and_durable_dedupe(self) -> None:
        self.assertIn("private func notifyTurnFinished", MODEL)
        self.assertIn("endLiveActivityTurn(.completed, replyText: finalText)", MODEL)
        self.assertIn("endLiveActivityTurn(outcome, replyText: finalText)", MODEL)
        self.assertIn("notifyTurnFinished(botID: bot, text: finalText, outcome: .completed", MODEL)
        self.assertIn("notifyTurnFinished(botID: bot, text: nil, outcome: .failed", MODEL)
        self.assertIn("rememberNotifiedIdentity(note.identity)", MODEL)
        self.assertIn("notifiedIdentitiesKey", MODEL)
        self.assertIn("ReplyNotificationPolicy.completionBody(raw, failureReason: failureReason)", MODEL)
        self.assertIn("Keys.notifiedPrefix + \"completed.\"", MODEL)

    def test_read_and_mark_all_reconcile_delivered_notifications(self) -> None:
        for token in ("public var replyNotificationRead", "clearDeliveredReplyAlerts(for: botID)",
                      "clearDeliveredReplyAlerts(for: \"room:\\(roomID)\")",
                      "for id in ids { clearDeliveredReplyAlerts(for: id) }",
                      "for room in rooms { clearDeliveredReplyAlerts(for: \"room:\\(room.id)\") }"):
            self.assertIn(token, MODEL)
        self.assertIn("model.replyNotificationRead = { conversationID in", ENV)
        self.assertIn("MobileReplyNotifier.shared.clearDelivered(for: conversationID)", ENV)
        self.assertIn("func clearDelivered(for conversationID: String)", NOTIFIER)

    def test_group_chat_completion_uses_group_and_speaker_identity(self) -> None:
        self.assertIn("private func raiseRoomReplyNotification", MODEL)
        self.assertIn("ReplyNotificationPolicy.shouldDeliverRoom", MODEL)
        self.assertIn("let title = speaker.isEmpty ? roomName : \"\\(roomName) · \\(speaker)\"", MODEL)
        self.assertIn("eventID: \"room:\\(room.id):\\(reply.eventID)\"", MODEL)
        self.assertIn("roomID: roomID", MODEL)
        self.assertIn("if url.host == \"room\"", APP)


class NotificationDeliveryLedger(unittest.TestCase):
    def test_notification_payload_is_scoped_and_background_add_acknowledged_before_marks(self) -> None:
        for token in ("content.threadIdentifier = note.threadIdentifier",
                      "\"deepLink\": note.deepLink", "\"hostID\"", "\"eventID\"",
                      "private static func add(_ request: UNNotificationRequest",
                      "await post(entry.note, center: center)",
                      "if ok {\n                    scheduled += 1\n                    advanced[entry.bot] = entry.note.at.timeIntervalSince1970",
                      "grandparent_placeholder"):
            if token == "grandparent_placeholder":
                continue
            self.assertIn(token, NOTIFIER)
        self.assertNotIn("advanced[bot] = timestamp", NOTIFIER)
        self.assertIn("persistNotified(host: host.host, marks: advanced)", NOTIFIER)
        self.assertIn("background notification not scheduled for \\(entry.bot); will retry", NOTIFIER)
        self.assertIn("content.body = note.body", NOTIFIER)

    def test_approval_actions_are_host_and_pending_request_scoped(self) -> None:
        self.assertIn("validateApprovalScope", NOTIFIER)
        self.assertIn("let wire = ApprovalWire(id: request.id, method: request.method, params: request.params,\n                                hostID: hostID, botID: botID)", NOTIFIER)
        self.assertIn("MobileReplyNotifier.shared.validateApprovalScope", ENV)
        self.assertIn("self.model.pendingRequests.contains { \"\\($0.id)\" == requestID }", ENV)
        self.assertIn("guard hostID == nil || hostID == self.model.cacheScopeKey", ENV)

    def test_tapped_notification_navigation_waits_for_roster_restore(self) -> None:
        self.assertIn("private func consumeBotOpenRequest()", APP)
        self.assertIn("guard let request = app.botToOpenRequest, !model.bots.isEmpty else { return }", APP)
        self.assertIn("private func consumeRoomOpenRequest()", APP)
        self.assertIn("guard let request = app.roomToOpenRequest, !model.rooms.isEmpty else { return }", APP)
        self.assertIn(".onChange(of: model.bots)", APP)


class RetainedLiveActivity(unittest.TestCase):
    def test_terminal_cards_end_with_default_and_outcome(self) -> None:
        self.assertIn("public var terminalOutcome: String?", ATTRS)
        self.assertIn("public var outcomeLabel: String?", ATTRS)
        self.assertIn('case "failed": return "Failed"', ATTRS)
        self.assertIn('case "interrupted": return "Interrupted"', ATTRS)
        self.assertIn("terminalOutcome: done.outcome.rawValue", COORD)
        self.assertIn("await card.end(content, dismissalPolicy: .default)", COORD)
        self.assertNotIn("dismissalPolicy: .immediate", COORD)
        self.assertIn("await leftover.end(content, dismissalPolicy: .default)", COORD)

    def test_completion_racing_request_is_retained_not_lost(self) -> None:
        self.assertIn("private var pendingTerminal:", COORD)
        self.assertIn("pendingTerminal = content", COORD)
        self.assertIn("await requested.end(terminal, dismissalPolicy: .default)", COORD)
        self.assertIn("if !requestInFlight", COORD)
        # completed leftovers are left untouched
        self.assertIn("phase != .done && (leftover.activityState == .active || leftover.activityState == .stale)", COORD)

    def test_progress_is_coalesced_and_terminal_fenced(self) -> None:
        self.assertIn("progressCoalesceNanoseconds", COORD)
        self.assertIn("progressTask?.cancel()", COORD)
        self.assertIn("guard self.terminalTurnID != turn else { return }", COORD)
        self.assertIn("guard newState != lastDesiredState else { return }", COORD)
        self.assertNotIn("abandonForSelectionChange", COORD)

    def test_identity_deep_link_and_stale_copy_are_accurate(self) -> None:
        for token in ("public var hostID: String?", "public var botID: String?",
                      "public var sessionID: String?", "public var turnID: String?",
                      "public var deepLink: String?"):
            self.assertIn(token, ATTRS)
        self.assertIn("hostID: model?.hostName", COORD)
        self.assertIn("turnID: turn.id.uuidString", COORD)
        self.assertIn(".widgetURL(context.attributes.deepLink.flatMap { URL(string: $0) })", WIDGET)
        self.assertIn("Updates unavailable; open to refresh.", WIDGET)
        self.assertIn("terminalOutcome: LiveTurnOutcome.interrupted.rawValue", COORD)


class HostPushReliability(unittest.TestCase):
    def test_watermark_only_advances_after_delivery_and_presence_is_live(self) -> None:
        announce = PUSH[PUSH.index("pub async fn announce"):PUSH.index("/// The bot's own face")]
        self.assertIn("failed_devices.push(target.device_id.clone())", announce)
        self.assertIn("watermark held for retry", announce)
        self.assertIn("if failed_devices.is_empty()", announce)
        self.assertIn("st.store.set_push_watch(profile, at);", announce)
        self.assertNotIn('if source == "human"', PUSH)
        self.assertIn("PRESENCE_SECONDS", announce)
        self.assertIn("keeping mark for retry", announce)
        self.assertIn("MIN_PUSH_SECONDS", announce)
        throttle = announce[announce.index("if at - previous < MIN_PUSH_SECONDS {"):announce.index("// No blanket human-prompt")]
        self.assertNotIn("set_push_watch", throttle, "a throttled reply must not consume the final result")

    def test_per_device_retry_is_bounded_and_does_not_consume_other_devices(self) -> None:
        for token in ("struct PendingNotice", "pending_devices: Vec<String>",
                      "MAX_RETRY_ATTEMPTS: u32 = 6", "RETRY_EXPIRY_SECONDS",
                      "fn retry_delay(attempts: u32) -> f64", "exponent", "retry expired",
                      "retry delivered to all pending devices"):
            self.assertIn(token, PUSH)


if __name__ == "__main__":
    unittest.main()
