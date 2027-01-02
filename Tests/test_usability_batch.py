"""Guards for the usability batch: Jobs hub, composer dock, approval actions, quote, search-earlier, share."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class UsabilityBatchTests(unittest.TestCase):
    def test_the_host_returns_each_routines_run_history(self) -> None:
        host = read("duned/src/routines_host.rs")
        self.assertIn('"runs": routine.runs,', host)
        self.assertIn('"run_count": routine.runs.len(),', host)

    def test_the_routine_model_decodes_owner_and_runs(self) -> None:
        model = read("Sources/DuneKit/Routines.swift")
        self.assertIn("public struct BotRoutineRun", model)
        self.assertIn("public let bot: String", model)
        self.assertIn("public let runs: [BotRoutineRun]", model)
        self.assertIn('if let raw = object["runs"] as? [[String: Any]]', model)
        self.assertIn('bot: object["bot"] as? String ?? ""', model)

    def test_one_hub_lists_every_bot_with_history_and_actions(self) -> None:
        client = read("Sources/DuneKit/EndlessSessionPointer.swift")
        self.assertIn("func allRoutinesOnHost() async throws -> [BotRoutine]", client)
        self.assertIn('bridgeGET("v1/routines", timeout: 20)', client)
        app = read("Sources/DuneAppKit/AppModel.swift")
        self.assertIn("public func allRoutines() async throws -> [BotRoutine]", app)
        hub = read("Sources/DuneUI/JobsHubSheet.swift")
        for part in ('section("Needs attention"', 'section("Scheduled"', 'section("Paused"',
                     'section("Completed"', "recorded run", "Run now", "Resume", "Delete"):
            self.assertIn(part, hub)
        phone = read("Apps/DuneMobile/Views/SettingsScreen.swift")
        self.assertIn("jobsSection", phone)
        self.assertIn("JobsHubSheet(", phone)
        mac = read("Apps/DuneMac/Views/MacSettingsView.swift")
        self.assertIn("case .jobs:", mac)
        self.assertIn("JobsSettingsTab", mac)

    def test_composer_dock_replaces_auto_modal(self) -> None:
        screen = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        arrival = screen[screen.index(".onChange(of: model.pendingRequests.count)"):]
        arrival = arrival[:arrival.index("        }")]
        self.assertNotIn("showApprovalSheet = true", arrival)
        self.assertIn("promptDockMinimized = false", arrival)
        dock = screen[screen.index("private func promptDock("):]
        dock = dock[:dock.index("private var composerArea")]
        self.assertIn("MobilePendingRequestCard(model: model, request: request)", dock)
        self.assertIn("promptDockMinimized", dock)
        self.assertIn("+\\(waiting - 1)", dock)
        self.assertIn("pendingPromptDock", dock)

    def test_approval_notifications_carry_approve_and_deny(self) -> None:
        notifier = read("Apps/DuneMobile/App/ReplyNotifications.swift")
        self.assertIn('approvalCategory = "DUNEBOT_APPROVAL"', notifier)
        self.assertIn('UNNotificationAction(identifier: approveAction, title: "Approve Once"', notifier)
        self.assertIn('UNNotificationAction(identifier: denyAction, title: "Deny"', notifier)
        self.assertIn("postApproval(botID: String, botName: String, hostID: String? = nil, request: ServerRequest)", notifier)
        self.assertIn("action == Self.approveAction", notifier)
        self.assertIn("onApprovalAction?(approvalRequest, true)", notifier)
        self.assertIn("onApprovalAction?(approvalRequest, false)", notifier)
        env = read("Apps/DuneMobile/App/AppEnvironment.swift")
        self.assertIn("model.pendingRequestRaised", env)
        self.assertIn("MobileReplyNotifier.shared.postApproval(", env)
        self.assertIn("await self.model.approve(request)", env)
        self.assertIn("await self.model.deny(request)", env)

    def test_selection_quote_reaches_the_reply_target(self) -> None:
        screen = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        self.assertIn(".environment(\\.quoteSelection, { text in model.quote(text) })", screen)
        selector = read("Apps/DuneMobile/Views/MobileSelectableText.swift")
        self.assertIn("editMenuForTextIn range: NSRange", selector)
        self.assertIn('UIAction(title: "Quote"', selector)
        app = read("Sources/DuneAppKit/AppModel.swift")
        self.assertIn("public func quote(_ selectedText: String)", app)
        self.assertIn('replyTarget = ReplyTarget(id: "quote-', app)

    def test_search_offers_the_older_stretch(self) -> None:
        screen = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        control = screen[screen.index("private var searchEarlierControl"):]
        control = control[:control.index("private var searchBar")]
        self.assertIn("model.hasEarlierHistory", control)
        self.assertIn("await model.loadEarlierHistory()", control)
        self.assertIn('"Search earlier messages"', control)
        self.assertIn("searchEarlierControl", screen)

    def test_share_extension_target_and_deeplink(self) -> None:
        project = read("project.yml")
        self.assertIn("DuneShareExtension:", project)
        self.assertIn("- target: DuneShareExtension", project)
        self.assertIn("NSExtensionActivationSupportsText: true", project)
        ext = read("Apps/DuneShareExtension/ShareViewController.swift")
        self.assertIn("class ShareViewController: UIViewController", ext)
        self.assertIn('comps.host = "share"', ext)
        self.assertIn("openURL:", ext)
        app = read("Apps/DuneMobile/DuneMobileApp.swift")
        self.assertIn('if url.host == "share" {', app)
        self.assertIn("model.draft = text", app)


if __name__ == "__main__":
    unittest.main()
