"""Categories are the host's fact, and both apps read the same one.

The bug this pins: a category was the *engine's* route (`bots.categories` on the relay socket).
Dunebot is a host with no engine, so filing a bot on the Mac wrote it nowhere, and the phone — which
asked the same absent route — drew every bot as Uncategorized. `AppModel.loadBotCategories` even
returned early on a host with no engine, so the host's own answer was never read.

What must stay true:

* the host keeps one file (`$DUNE_HOME/categories.json`, `0600`, written by temp+rename) and a bot's
  group is a field of the **bot** — `GET /v1/bots` carries `category`;
* the Mac's sheet and row menu write through the host route, and the phone draws the same grouping
  from the same field (`BotGrouping` folds whatever `BotCategoryState` says);
* the precedence — host first, engine only when the host answers `engine_only`/404 — lives in **one**
  place (`Sources/DuneAppKit/BotCategoryRoutes.swift`) and nothing prefers the engine over an
  answered host.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
DUNED = ROOT / "duned" / "src"
CATEGORIES = (DUNED / "categories.rs").read_text(encoding="utf-8")
BOT_ADMIN = (DUNED / "bot_admin.rs").read_text(encoding="utf-8")
BOTS_INDEX = (DUNED / "bots_index.rs").read_text(encoding="utf-8")
MAIN = (DUNED / "main.rs").read_text(encoding="utf-8")

MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "Sources" / "DuneAppKit" / "BotCategoryRoutes.swift").read_text(encoding="utf-8")
GROUPING = (ROOT / "Sources" / "DuneAppKit" / "BotGrouping.swift").read_text(encoding="utf-8")
HOST_CLIENT = (ROOT / "Sources" / "DuneKit" / "HostCategories.swift").read_text(encoding="utf-8")
STATE = (ROOT / "Sources" / "DuneKit" / "BotCategories.swift").read_text(encoding="utf-8")
BOTS_EVENTS = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")

MAC_SIDEBAR = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift").read_text(encoding="utf-8")
MAC_MENU = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotRowMenu.swift").read_text(encoding="utf-8")
MAC_SHEET = (ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotCategorySheet.swift").read_text(encoding="utf-8")
IOS_LIST = (ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift").read_text(encoding="utf-8")


def swift_sources() -> dict[pathlib.Path, str]:
    found: dict[pathlib.Path, str] = {}
    for pattern in ("Sources/**/*.swift", "Apps/**/*.swift"):
        for path in ROOT.glob(pattern):
            found[path] = path.read_text(encoding="utf-8")
    return found


SWIFT = swift_sources()


class TheHostOwnsTheFile(unittest.TestCase):
    def test_one_private_atomic_file(self) -> None:
        self.assertIn('pub const FILE: &str = "categories.json"', CATEGORIES)
        # 0600 on the temp file *and* after it lands, then a rename: a reader sees one document.
        self.assertIn(".mode(0o600)", CATEGORIES)
        self.assertIn("Permissions::from_mode(0o600)", CATEGORIES)
        self.assertIn("std::fs::rename(&temporary, &path)", CATEGORIES)
        self.assertIn("file.sync_all()", CATEGORIES)

    def test_the_document_is_names_and_an_order(self) -> None:
        self.assertIn('json!({"name": c.name, "order": c.order})', CATEGORIES)
        self.assertIn('"order": names', CATEGORIES)
        self.assertIn("pub fn arranged(&self)", CATEGORIES)

    def test_every_verb_lives_on_the_host(self) -> None:
        for verb in ("pub fn create(", "pub fn rename(", "pub fn reorder(", "pub fn delete(",
                     "pub fn assign("):
            self.assertIn(verb, CATEGORIES, verb)
        self.assertIn('"/v1/categories"', MAIN)
        self.assertIn('"/v1/categories/{name}"', MAIN)
        self.assertIn("categories::create_route", MAIN)
        self.assertIn("categories::patch_route", MAIN)
        self.assertIn("categories::delete_route", MAIN)

    def test_a_bot_s_group_is_a_field_of_the_bot(self) -> None:
        # Both answers carry it, from one reader, so the sheet and the list cannot disagree.
        self.assertIn('"category": categories.category_of(bot)', BOTS_INDEX)
        self.assertIn('"category": crate::categories::read(home)', BOT_ADMIN)
        self.assertIn("pub category: Option<Option<String>>", BOT_ADMIN)
        self.assertIn("crate::categories::assign_from_edit(home, bot, target.as_deref())", BOT_ADMIN)

    def test_every_refusal_is_a_sentence(self) -> None:
        for sentence in (
            '"a category needs a name"',
            "a category name is at most {MAX_NAME_CHARS} characters",
            "a category called `{name}` already exists on this host",
            "there is no bot called `{bot}` on this host",
            "there is no category called `{name}` on this host",
        ):
            self.assertIn(sentence, CATEGORIES, sentence)

    def test_deleting_a_group_leaves_the_bots(self) -> None:
        body = CATEGORIES.split("pub fn delete(", 1)[1].split("/// Put a bot in a group", 1)[0]
        self.assertIn("categories.bots.remove(&bot)", body)
        self.assertNotIn("remove_dir_all", body)
        self.assertNotIn("purge", body)


class TheMacWritesThroughTheHost(unittest.TestCase):
    def test_the_sheet_and_the_row_menu_go_through_the_model(self) -> None:
        # One door on the Mac: `AppModel.setBotCategory`, which routes to the host.
        self.assertIn("model.setBotCategory(", MAC_SIDEBAR)
        self.assertIn("model.setBotCategory(", IOS_LIST)
        self.assertIn("model.addBotCategory(", MAC_SIDEBAR)

    def test_the_assign_is_the_host_route(self) -> None:
        self.assertIn("host: { client in\n                try await client.assign(bot: botID, category: categoryID)", MODEL)
        self.assertIn('let path = "v1/bots/" + (try Self.pathComponent(bot))', HOST_CLIENT)
        self.assertIn('let body: [String: Any] = ["category": category ?? NSNull()]', HOST_CLIENT)

    def test_every_write_offers_the_host_first(self) -> None:
        for call in ("$0.create(name: name)", "$0.rename(from: id, to: name)", "$0.delete(name: id)",
                     "$0.reorder(names: ids)",
                     "client.assign(bot: botID, category: categoryID)"):
            self.assertIn(call, MODEL, call)


class ThePhoneDrawsTheHostSGrouping(unittest.TestCase):
    def test_the_list_is_folded_by_the_shared_grouping(self) -> None:
        self.assertIn("ForEach(model.botGroups)", IOS_LIST)
        self.assertIn("state: drawnCategoryState", MODEL)

    def test_a_host_grouping_reads_the_bot_s_own_field(self) -> None:
        body = MODEL.split("private var drawnCategoryState", 1)[1].split("public func categoryID", 1)[0]
        self.assertIn("guard botCategorySource == .host else { return botCategoryState }", body)
        self.assertIn("if let category = bot.category", body)
        # The roster carries it, and the roster is what the phone reads.
        self.assertIn('category: (row["category"] as? String).flatMap(Self.nonEmpty)', BOTS_EVENTS)
        self.assertIn("model: row.model ?? existing.model", MODEL)

    def test_an_engine_document_still_decodes(self) -> None:
        # One decoder for both shapes: the host's `{name, order}` and the engine's `{id, name}`.
        self.assertIn('let id = (entry["id"] as? String) ?? name', STATE)


class ThePrecedenceIsOnePlace(unittest.TestCase):
    def test_the_host_is_asked_first(self) -> None:
        host_at = ROUTES.index("return Answer(state: try await call(host), source: .host)")
        fallback_at = ROUTES.index("catch let error as HostCategoryError where error.meansEngineOwns")
        engine_at = ROUTES.index("return Answer(state: try await engine(), source: .engine)")
        self.assertLess(host_at, fallback_at, "the host call must come before any fallback")
        self.assertLess(fallback_at, engine_at, "the engine is only reached through the fallback")

    def test_only_the_host_s_own_refusal_means_fall_back(self) -> None:
        self.assertIn("case .engineOnly: return true", HOST_CLIENT)
        self.assertIn("return status == 404 || status == 501", HOST_CLIENT)
        # …and the rule is consulted in exactly one file.
        users = [path.name for path, text in SWIFT.items() if "meansEngineOwns" in text]
        self.assertEqual(sorted(users), ["BotCategoryRoutes.swift", "HostCategories.swift"], users)

    def test_the_app_never_reads_the_engine_before_an_answered_host(self) -> None:
        body = MODEL.split("public func loadBotCategories()", 1)[1].split("private func writeBotCategories", 1)[0]
        # The early-out that *was* the bug: a host with no engine returned before reading anything.
        self.assertNotIn("guard enginePresence != .absent else { return }", body)
        self.assertIn("host: { try await $0.categories() }", body)
        self.assertIn("engine: { [client] in try await client.botCategories() }", body)
        # The engine document is read in one place only — the fallback closure.
        self.assertEqual(MODEL.count("client.botCategories()"), 1)

    def test_the_engine_fallback_is_every_verb_not_just_the_read(self) -> None:
        for call in ("client.createBotCategory(name: name)", "client.renameBotCategory(id: id, name: name)",
                     "client.deleteBotCategory(id: id)", "client.reorderBotCategories(ids: ids)",
                     "client.setBotCategory(profile: botID, categoryID: categoryID)"):
            self.assertIn(call, MODEL, call)

    def test_the_host_says_engine_only_without_writing_anything(self) -> None:
        self.assertIn('"code": "engine_only"', CATEGORIES)
        self.assertIn("fn host_serves(st: &AppState)", CATEGORIES)
        self.assertIn("if engine_owns(&st.engine_home)", CATEGORIES)


class TheDocsSayWhereTheyLive(unittest.TestCase):
    def test_the_matrix_row_is_the_host_s_now(self) -> None:
        matrix = (ROOT / "docs" / "FEATURE_MATRIX.md").read_text(encoding="utf-8")
        row = next(line for line in matrix.splitlines() if line.startswith("| Categories:"))
        self.assertIn("`GET /v1/categories`", row)
        self.assertIn("`POST /v1/categories`", row)
        self.assertIn("`PATCH /v1/categories`", row)
        self.assertIn("DELETE /v1/categories/{name}", row)
        self.assertIn("| host", row)
        self.assertNotIn("engineOnly", row)
        # The pre-file contract has its own row, because the apps still fall back to it.
        legacy = next(line for line in matrix.splitlines() if line.startswith("| Categories, the old"))
        self.assertIn("`GET /v1/bot-categories`", legacy)
        self.assertIn("| host", legacy)

    def test_apps_md_says_which_file(self) -> None:
        apps = (ROOT / "docs" / "APPS.md").read_text(encoding="utf-8")
        self.assertIn("$DUNE_HOME/categories.json", apps)
        self.assertIn("`PATCH /v1/bots/{bot}`", apps)
        self.assertIn("Uncategorized", apps)


if __name__ == "__main__":
    unittest.main()
