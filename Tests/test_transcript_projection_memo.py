"""Performance contracts for the fixed-height iPhone transcript and shared live turn reducer."""
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Apps/DuneMobile/Chat/ChatRowModel.swift").read_text(encoding="utf-8")
SCREEN = (ROOT / "Apps/DuneMobile/Views/ConversationScreen.swift").read_text(encoding="utf-8")
APP = (ROOT / "Sources/DuneAppKit/AppModel.swift").read_text(encoding="utf-8")


class TranscriptProjectionMemoTests(unittest.TestCase):
    def test_table_indexes_the_visible_snapshot_once_instead_of_scanning_per_row(self):
        table = SCREEN.split("private var chatTableRows: [ChatTableRow]", 1)[1].split("\n    ///", 1)[0]
        self.assertEqual(table.count("model.visibleTranscript"), 1)
        self.assertIn("Dictionary(visibleTranscript.map", table)
        self.assertIn("uniquingKeysWith: { first, _ in first }", table)
        self.assertIn("entryID.flatMap { entriesByID[$0] }", table)
        self.assertNotIn(".first(where:", table)

    def test_streaming_projection_is_not_a_historical_cache_dependency(self):
        config = MODEL.split("var historicalConfiguration: Self", 1)[1].split("\n    }", 1)[0]
        for name in ("streamingText", "liveToolPhrase", "compactionNotice",
                     "pendingRequestsVisible", "pendingCount", "hasEarlierHistory", "historyTotal"):
            self.assertIn("copy." + name + " =", config)
        for name in ("isStreaming", "rowWidth", "transcriptGeneration", "selectedSessionID",
                     "selectedSearchID", "reactions", "cardStates", "expandedBodies",
                     "runningToolIDs", "measurementEnvironment"):
            self.assertNotIn("copy." + name + " =", config)
        self.assertIn("Key(rows: rows, config: config.historicalConfiguration)", MODEL)
        self.assertIn("cache: historicalRowCache", SCREEN)
        self.assertIn("return assemble(historical: historical, config: config)", MODEL)

    def test_dirty_rows_reuse_drafts_but_recompute_neighbour_layout(self):
        self.assertIn("draftMemo.resolve(inputs, configuration: config.draftConfiguration)", MODEL)
        self.assertIn("build($0.row)", MODEL)
        self.assertIn("makeDrafts(from: [$0], config: config)", MODEL)
        self.assertIn("ChatRowBuilder.applyRunsAndGaps(drafts.map", MODEL)
        self.assertIn("recordRowDraftProjection(hits: result.hits, misses: result.misses)", MODEL)
        memo = (ROOT / "Sources/DuneKit/TranscriptProjectionMemo.swift").read_text()
        self.assertIn("previous.row == row", memo)
        self.assertIn("cached = next", memo)
        self.assertIn("rows.count - limit", memo)

    def test_local_state_only_invalidates_own_draft(self):
        scope = MODEL.split("var draftConfiguration: Self", 1)[1].split("\n    }", 1)[0]
        for name in ("reactions", "cardStates", "collapsedReasoning", "expandedTools",
                     "expandedToolRuns", "collapsedCommentary", "expandedBodies",
                     "runningToolIDs", "selectedSearchID", "readAloudEntryID"):
            self.assertIn("copy." + name + " =", scope)
            self.assertIn("config." + name, MODEL.split("private struct EntryDependencies", 1)[1].split("    func rows(", 1)[0])
        for name in ("isStreaming", "rowWidth", "transcriptGeneration", "selectedSessionID",
                     "cardsEnabled", "a2uiEnabled", "measurementEnvironment"):
            self.assertNotIn("copy." + name + " =", scope)
        self.assertIn("run.entries.map { EntryDependencies($0.id, config: config) }", MODEL)
        self.assertIn("cardIndex.states(for: entry.id)", MODEL)
        self.assertIn("DraftInput(row: row, dependencies: dependencies)", MODEL)

    def test_measurement_environment_invalidates_cache_and_controller(self):
        for needle in ("TypeScale.factor", "preferredContentSizeCategory.rawValue",
                       "Locale.current.identifier", "calendar.startOfDay"):
            self.assertIn(needle, MODEL)
        self.assertIn("config.measurementEnvironment = measurementEnvironment", SCREEN)
        self.assertIn("measurementFingerprint = measurementEnvironment.hashValue", SCREEN)

    def test_token_deltas_do_not_republish_already_true_run_flags(self):
        delta = APP.split("case .messageDelta(let session, let text):", 1)[1].split("case .botMessage", 1)[0]
        self.assertEqual(delta.count("if !isStreaming { isStreaming = true }"), 2)
        self.assertEqual(delta.count("if !runningSessions.contains(session) { runningSessions.insert(session) }"), 2)
        self.assertIn("appendStreamed(text)", delta)
        self.assertIn("appendReasoning(text)", delta)
        self.assertIn("if next.state(for: bot) != before { botActivityTracker = next }", APP)


if __name__ == "__main__":
    unittest.main()
