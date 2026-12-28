"""Guards for the visible More hub batch: hub, queue strip, usage/status, tasks, artifacts, export, Mac parity."""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]


def read(rel: str) -> str:
    return (ROOT / rel).read_text(encoding="utf-8")


class VisibleBatchTests(unittest.TestCase):
    def test_more_hub_tiles_search_pin_and_entries(self) -> None:
        hub = read("Sources/DuneUI/MoreHub.swift")
        for text in ("public struct MoreHubView: View", "Search the hub", "PINNED ARTIFACTS",
                     "LIVE ARTIFACT TILES", 'title: "Jobs"', 'title: "Usage"', 'title: "Status"',
                     'title: "Tasks"', 'title: "Artifacts"', 'title: "Settings"',
                     "public final class ArtifactPins"):
            self.assertIn(text, hub)
        phone = read("Apps/DuneMobile/Views/BotListScreen.swift")
        self.assertIn("route = .moreHub", phone)
        self.assertIn('identifier: "botList.more"', phone)
        self.assertIn("bottomPill", phone)
        self.assertIn(".duneGlass(Capsule(), interactive: true)", phone)
        self.assertIn("MoreHubView(", phone)
        mac = read("Apps/DuneMac/Workspace/WorkspaceRoot.swift")
        self.assertIn("duneShowMoreHub", mac)
        self.assertIn("MoreHubView(", mac)
        sidebar = read("Apps/DuneMac/Sidebar/BotSidebarView.swift")
        self.assertIn('DuneIconButton("square.grid.2x2", label: "More hub"', sidebar)

    def test_host_insights_routes(self) -> None:
        host = read("duned/src/insights.rs")
        for part in ("pub async fn tasks_list", "pub async fn task_add", "pub async fn task_update",
                     "pub async fn task_delete", "pub async fn artifacts_list", "pub async fn status_report"):
            self.assertIn(part, host)
        main = read("duned/src/main.rs")
        self.assertIn('"/v1/insights/tasks"', main)
        self.assertIn('"/v1/insights/artifacts"', main)
        self.assertIn('"/v1/insights/status"', main)
        store = read("duned/src/store.rs")
        self.assertIn("pub fn usage_daily", store)
        self.assertIn("pub fn usage_by_model", store)
        self.assertIn("pub fn delete_queued_message", store)
        usage = read("duned/src/usage.rs")
        self.assertIn('"daily": st.store.usage_daily(since)', usage)
        self.assertIn('"models": st.store.usage_by_model()', usage)

    def test_queue_strip_and_host_queue_routes(self) -> None:
        strip = read("Apps/DuneMobile/Views/QueuedStrip.swift")
        self.assertIn('"CACHED QUEUE · \\(entries.count)"', strip)
        self.assertIn('"QUEUED · \\(entries.count)"', strip)
        self.assertIn(".disabled(busy || cached)", strip)
        self.assertIn('accessibilityLabel("Edit queued message")', strip)
        self.assertIn('accessibilityLabel("Send queued message now")', strip)
        self.assertIn('accessibilityLabel("Delete queued message")', strip)
        screen = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        self.assertIn("QueuedStrip(entries: model.queuedEntries", screen)
        self.assertIn("await model.cancelQueued(entry)", screen)
        self.assertIn("await model.sendQueuedNow(entry)", screen)
        model = read("Sources/DuneAppKit/AppModel.swift")
        self.assertIn("public var queuedEntries", model)
        self.assertIn("public func cancelQueued", model)
        self.assertIn("public func sendQueuedNow", model)
        turn = read("duned/src/harness_turn.rs")
        self.assertIn("fn remove_queued", turn)
        self.assertIn("fn promote_queued", turn)
        self.assertIn("pub async fn delete_queued", turn)
        self.assertIn("pub async fn send_queued_now", turn)
        main = read("duned/src/main.rs")
        self.assertIn('"/v1/bots/{profile}/queue/{row}"', main)

    def test_usage_status_tasks_artifacts_pages(self) -> None:
        hub = read("Sources/DuneUI/MoreHub.swift")
        self.assertIn("public struct UsagePage: View", hub)
        self.assertIn("public struct StatusPage: View", hub)
        self.assertIn("public struct TasksPage: View", hub)
        self.assertIn("public struct ArtifactsPage: View", hub)
        self.assertIn("TOKENS BY DAY", hub)
        self.assertIn('TextField("Add a task"', hub)
        client = read("Sources/DuneKit/EndlessSessionPointer.swift")
        for method in ("func hostUsageSummary()", "func hostStatusReport()", "func tasksOnHost()",
                       "func addTaskOnHost(", "func artifactsOnHost()", "func deleteQueuedMessage(",
                       "func sendQueuedMessageNow("):
            self.assertIn(method, client)

    def test_share_chat_export_in_drawer(self) -> None:
        sheet = read("Apps/DuneMobile/Views/ChatExportSheet.swift")
        for text in ("struct ChatExportSheet: View", 'case markdown = "Markdown"', 'case html = "HTML"',
                     'case json = "JSON"', "ShareLink(item: fileURL)", "Share Chat"):
            self.assertIn(text, sheet)
        screen = read("Apps/DuneMobile/Views/ConversationScreen.swift")
        self.assertIn("onShareChat: { openRoute(.export) }", screen)
        self.assertIn("ChatExportSheet(botName: title", screen)
        drawer = read("Apps/DuneMobile/Views/ConversationDrawer.swift")
        self.assertIn('row("Share chat", systemImage: "square.and.arrow.up", run: onShareChat)', drawer)

    def test_mac_parity_peek_quote_search_earlier(self) -> None:
        root = read("Apps/DuneMac/Workspace/WorkspaceRoot.swift")
        self.assertIn("ReplyPeekBanner(notice: peek", root)
        self.assertIn("note.botID != store.model.selectedBotID", root)
        self.assertIn("store.selectBot(peek.botID)", root)
        menu = read("Sources/DuneUI/MessageMenuRow.swift")
        self.assertIn("static func quote(", menu)
        row = read("Apps/DuneMac/Conversation/TranscriptRowView.swift")
        self.assertIn("rows.append(.quote { onQuote(entry) })", row)
        scroll = read("Apps/DuneMac/Conversation/TranscriptScroll.swift")
        self.assertIn("onQuote: { model.quote($0.text) }", scroll)
        self.assertIn("await model.loadEarlierHistory()", scroll)
        self.assertIn('accessibilityIdentifier("searchEarlierMessages")', scroll)


if __name__ == "__main__":
    unittest.main()
