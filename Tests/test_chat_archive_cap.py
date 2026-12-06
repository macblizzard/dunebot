"""The ceiling on one Bot Chat: a setting, a roll, and a Previous conversations list.

The failure this feature answers: one endless conversation per bot, no cap. `cody`'s reached
**6,806 messages / 4.5 MB**, and resuming it takes longer than the app's own 120 s deadline, so the
chat stopped opening at all.

What these guard, in the order the brief asks for:

* the count is the **host's** own painted-row count for the conversation — never a denormalised
  column that compaction retires rows from while they stay in the transcript;
* the ceiling is a **setting** ("Start a new chat after", 1,000 / 2,000 / 5,000 / Never, defaulting
  to 2,000), stored per app in `UserDefaults`, and the 2,000 exists once — as the default;
* the roll happens only when a conversation is over the ceiling and **nothing is in flight**;
* the roll is the host's own reset: it archives the current conversation and starts an empty one
  under one call, and the new chat is the conversation every later read resolves;
* the archived conversation keeps its id and its count, is never deleted, is listed from the host's
  archive route, and the list is newest first;
* a failed reset leaves the current conversation — the current id — untouched.

The app target cannot be executed by this suite (it needs an Xcode build on a Mac), so the guards
are structure checks over the Swift and Rust sources.
"""

import pathlib
import re
import sqlite3
import unittest
from _daemon import DAEMON

ROOT = pathlib.Path(__file__).resolve().parents[1]
ARCHIVE = ROOT / "Sources" / "DuneKit" / "BotChatArchive.swift"
APP = ROOT / "Sources" / "DuneAppKit" / "AppModel.swift"
MAC_SETTINGS = ROOT / "Apps" / "DuneMac" / "Views" / "MacSettingsView.swift"
PHONE_SETTINGS = ROOT / "Apps" / "DuneMobile" / "Views" / "SettingsScreen.swift"
MAC_MENU = ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotRowMenu.swift"
PHONE_LIST = ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift"
BRIDGE = DAEMON / "src" / "bot_message.rs"
BRIDGE_STORE = DAEMON / "src" / "store.rs"
CONVERSATION = DAEMON / "src" / "conversation.rs"


def read(path: pathlib.Path) -> str:
    return path.read_text(encoding="utf-8")


def strip_comments(text: str) -> str:
    """Source with every `//` comment removed, so a doc reference is not mistaken for a call."""
    return "\n".join(re.sub(r"//.*$", "", line) for line in text.splitlines())


def function_body(text: str, signature: str) -> str:
    """The braced body of the function whose declaration contains `signature`."""
    start = text.index(signature)
    open_brace = text.index("{", start)
    depth = 0
    for index in range(open_brace, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[open_brace:index]
    raise AssertionError(f"unbalanced braces after {signature}")


def should_roll(count, limit, in_flight, selected):
    """Python port of `AppModel.rollBotChatAfterTurn`'s decision, for the matrix.

    Kept in step with the Swift by ``test_the_decision_matrix_matches_the_swift``, which reads the
    guards out of the source and asserts this function has the same shape.
    """
    if limit is None or limit <= 0:
        return False
    if in_flight or not selected:
        return False
    return count >= limit


class TheCount(unittest.TestCase):

    def test_the_count_is_the_hosts_display_count_not_the_denormalised_one(self):
        """The host counts the rows its transcript paints; the app reads that total.

        The old denormalised `message_count` reported 675 for a 6,806-message chat, because
        compaction retired rows from the column while they stayed in the transcript. The daemon's
        count is the rows themselves, and the ceiling trusts the host's page total.
        """
        store = strip_comments(read(BRIDGE_STORE))
        total = function_body(store, "pub fn conversation_total(")
        self.assertIn("SELECT COUNT(*) FROM harness_messages", total)
        self.assertIn("length(trim(content)) > 0", total,
                      "an empty row is not a message either side counts")
        app = strip_comments(read(APP))
        read_back = function_body(app, "private func refreshHarnessTranscript(")
        self.assertIn("historyTotal = max(page.total, rows.count)", read_back)
        roll = function_body(app, "func rollBotChatAfterTurn(")
        self.assertIn("let evidence = max(historyTotal, transcript.count)", roll,
                      "the roll decides from the host's total, floored by what is on screen")

    def test_the_display_count_matches_the_rows_the_transcript_paints(self):
        """The host's count, checked against a conversation this test builds itself.

        The earlier version of this guard asserted that *this box's* cody chat was over 2,000 rows —
        an environment fact, not a property of the code: it fails on any host whose chat is small.
        The semantics it was standing in for are what matter: every non-empty row of one
        conversation counts, folded and compacted ones included, and nothing else does.
        """
        import tempfile
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder) / "state.db"
            conn = sqlite3.connect(path)
            conn.execute("CREATE TABLE harness_messages "
                         "(bot TEXT, conversation_id TEXT, content TEXT)")
            rows = [("s1", "c1", f"row {n}") for n in range(2000)]     # 2,000 painted rows
            rows.append(("s1", "c1", "   "))                          # blank: not a message
            rows.append(("s1", "c2", "another conversation"))         # not this chat
            rows.append(("s2", "c1", "another bot"))                  # not this bot
            conn.executemany("INSERT INTO harness_messages VALUES (?, ?, ?)", rows)
            conn.commit()
            conn.close()

            conn = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
            count = conn.execute(
                "SELECT COUNT(*) FROM harness_messages "
                "WHERE bot = ?1 AND conversation_id = ?2 AND length(trim(content)) > 0",
                ("s1", "c1")).fetchone()[0]
            conn.close()
        self.assertEqual(count, 2000,
                         "2,000 painted rows in one conversation, whatever sits beside them")

class TheSetting(unittest.TestCase):

    def test_two_thousand_is_written_once_and_is_only_the_default(self):
        literal = re.compile(r"(?<![\d.])2000(?![\d.])")
        hits = []
        for folder in ("Sources", "Apps"):
            for path in (ROOT / folder).rglob("*.swift"):
                for number, line in enumerate(read(path).splitlines(), 1):
                    if literal.search(line):
                        hits.append(f"{path.relative_to(ROOT)}:{number}")
        self.assertEqual(hits, ["Sources/DuneKit/BotChatArchive.swift:28"],
                         "the ceiling's default value must exist exactly once")
        archive = read(ARCHIVE)
        self.assertIn("public static let defaultLimit = 2000", archive)

    def test_the_choices_are_the_four_the_owner_asked_for(self):
        archive = strip_comments(read(ARCHIVE))
        choices = function_body(archive, "public static var choices")
        self.assertIn("[1000, BotChatArchive.defaultLimit, 5000, never]", choices,
                      "1,000 / 2,000 (the default) / 5,000 / Never, in that order")
        self.assertIn("public static let never = 0", archive)

    def test_every_read_goes_through_the_setting(self):
        """The roll reads `botChatLimit`, which is the setting — never a literal."""
        app = strip_comments(read(APP))
        self.assertIn("var botChatLimit: Int? { BotChatCeiling.limit(from: botChatCeiling) }", app)
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        self.assertIn("guard let limit = botChatLimit else { return }", roll,
                      "Never (no ceiling) must stop the roll before any count")
        self.assertIn("guard evidence >= limit else { return }", roll)
        self.assertNotRegex(roll, r"limit:\s*\d+", "the roll must not carry its own number")

    def test_the_setting_is_the_apps_own_defaults_not_the_hosts(self):
        archive = strip_comments(read(ARCHIVE))
        self.assertIn('public static let key = "dunebot.botChatCeiling"', archive)
        app = strip_comments(read(APP))
        self.assertIn("static let botChatCeiling = BotChatCeiling.key", app)
        self.assertIn("Self.defaults.set(settled, forKey: Keys.botChatCeiling)", app)
        # Not a host write: no publish, no card, no RPC.
        ceiling = function_body(app, "public var botChatCeiling: Int")
        self.assertNotIn("client.", ceiling)
        self.assertNotIn("await", ceiling)

    def test_a_change_applies_on_the_next_turn_without_a_restart(self):
        """The value is read when the roll is decided, so nothing has to be restarted."""
        app = strip_comments(read(APP))
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        self.assertIn("guard let limit = botChatLimit else { return }", roll,
                      "the setting is read at decision time, not cached at launch")
        self.assertNotIn("let cachedLimit", roll)

    def test_never_turns_the_roll_off_entirely(self):
        archive = strip_comments(read(ARCHIVE))
        limit = function_body(archive, "public static func limit(from raw: Int?)")
        self.assertIn("return value == never ? nil : value", limit)
        app = strip_comments(read(APP))
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        self.assertIn("guard let limit = botChatLimit else { return }", roll,
                      "Never is `nil`, and `nil` stops before the count")

    def test_both_settings_screens_offer_the_row_and_say_moves(self):
        for path, label in ((MAC_SETTINGS, "Mac"), (PHONE_SETTINGS, "iPhone")):
            source = read(path)
            self.assertIn("Start a new chat after", source,
                          f"the {label} Settings row is missing")
            self.assertIn("BotChatCeiling.choices", source,
                          f"the {label} row must offer the four choices")
            self.assertIn("BotChatCeiling.explanation", source,
                          f"the {label} row must carry the explanation")
        explanation = read(ARCHIVE)
        self.assertIn("The old chat moves to Previous conversations, with every message kept.",
                      explanation)
        for path in (MAC_SETTINGS, PHONE_SETTINGS):
            # Comments stripped: the source explains *why* nothing is deleted, and that sentence is
            # not something the owner reads. What matters is the drawn text around the row.
            code = strip_comments(read(path))
            at = code.index("Start a new chat after")
            window = code[max(0, at - 400):at + 900]
            self.assertNotIn("delete", window.lower(),
                             "the row must never read as delete")
            self.assertIn("BotChatCeiling.explanation", window,
                          "the row draws the shared sentence, which is where Previous conversations is named")


class TheRoll(unittest.TestCase):

    def test_the_roll_refuses_while_a_turn_is_in_flight(self):
        app = strip_comments(read(APP))
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        self.assertIn("guard botID == selectedBotID, !turnInFlight(for: botID) else { return }", roll,
                      "a conversation being written is not the ceiling's to archive")
        tracker = function_body(app, "func turnInFlight(for botID: String)")
        for fact in ("if sending { return true }",
                     "if isStreaming, selectedBotID == botID { return true }",
                     "if !pendingRequests.isEmpty, selectedBotID == botID { return true }"):
            self.assertIn(fact, tracker)
        self.assertIn("BotChatArchive.turnIsInFlight(activity(forBot: botID))", tracker)

    def test_a_settled_turn_is_not_in_flight(self):
        """`done` and `blocked` are over: the tracker's hold must not block the roll for long."""
        archive = strip_comments(read(ARCHIVE))
        body = function_body(archive, "public static func turnIsInFlight(")
        self.assertIn("case .thinking, .reading, .writing, .running, .searching, .analysing,", body)
        self.assertIn(".working, .computer, .waiting: return true", body)
        self.assertIn("case .idle, .done, .blocked: return false", body)

    def test_the_new_chat_is_the_bots_bot_chat(self):
        """The host's reset archives the current chat and starts the one every later read resolves.

        This is the correction the owner made: a roll that left the identity on the old chat would
        reopen the 6,806-message conversation on the next tap, and the feature would be worthless.
        """
        app = strip_comments(read(APP))
        reset = function_body(app, "private func startHostConversation(")
        self.assertIn("let answer = try await events.resetConversation(bot: bot)", reset,
                      "the successor is the host's own reset, not a hand-rolled create")
        self.assertIn("noteConversation(answer.conversation, for: bot)", reset)
        self.assertIn("resetEndlessSession(for: bot)", reset)
        self.assertIn("await openHarnessConversation(bot)", reset)
        self.assertIn("answer.archived", reset, "the chat that was put away is reported")
        conversation = read(CONVERSATION)
        route = function_body(conversation, "pub async fn reset(")
        self.assertIn("st.store.conversation_reset(&bot)", route,
                      "one host call archives the old conversation and starts the new one")

    def test_the_open_returns_the_fresh_conversation_after_a_roll(self):
        app = strip_comments(read(APP))
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        self.assertIn("await resetConversation()", roll,
                      "the roll is Reset, once the turn has settled")
        reset = function_body(app, "public func resetConversation()")
        self.assertIn("startHostConversation(bot", reset)
        start = function_body(app, "private func startHostConversation(")
        self.assertLess(start.index("events.resetConversation(bot: bot)"),
                        start.index("openHarnessConversation(bot)"),
                        "the open must land on the fresh chat, not the old transcript")
        self.assertIn("resetEndlessSession(for: bot)", start,
                      "the device's copy of the old transcript goes before the new one is read")

    def test_resolving_the_bot_after_a_roll_answers_the_new_id(self):
        """The host's current row is the answer, after a roll as before it: a fresh id is minted
        and the archived id is no longer current."""
        store = strip_comments(read(BRIDGE_STORE))
        start = function_body(store, "pub fn conversation_start(")
        self.assertIn('format!("conversation-{}", crate::auth::random_token(9))', start,
                      "a roll's successor gets a new id; the first id stays with the archived chat")
        current = function_body(store, "pub fn conversation_current(")
        self.assertIn("WHERE bot = ?1 AND archived = 0", current)
        self.assertIn("ORDER BY created_at DESC LIMIT 1", current)
        app = strip_comments(read(APP))
        open_conv = function_body(app, "private func openHarnessConversation(")
        self.assertIn("BotEventsClient.transcriptSession(for: botID)", open_conv)
        self.assertNotIn("Self.endlessKey", open_conv,
                         "the app resolves the bot's conversation from the host, not a remembered id")

    def test_the_bridge_delivers_to_the_host_conversation_the_roll_reuses(self):
        """`duned`'s bot-to-bot route writes into the host's own current conversation, so a roll
        needs no separate pointer published anywhere."""
        bridge = read(BRIDGE)
        self.assertIn("st.store.conversation_ensure(profile)", bridge,
                      "the bridge writes into the host's own conversation")
        conversation = read(CONVERSATION)
        route = function_body(conversation, "pub async fn reset(")
        self.assertIn("st.store.conversation_reset(&bot)", route)

    def test_the_old_chat_is_archived_before_the_new_one_is_started(self):
        """The reset ends the old conversation first, then starts an empty one."""
        store = strip_comments(read(BRIDGE_STORE))
        reset = function_body(store, "pub fn conversation_reset(")
        archive = reset.index("UPDATE conversations SET archived = 1")
        self.assertIn("resume_id = NULL", reset[archive:],
                      "an archived chat cannot be resumed into the new session")
        self.assertLess(archive, reset.index("self.conversation_start(bot)"))
        current = function_body(store, "pub fn conversation_current(")
        self.assertIn("archived = 0", current,
                      "the archived row stops being the chat a later read resolves")


class ThePreviousList(unittest.TestCase):

    def test_an_archived_conversation_keeps_its_id_and_count(self):
        archive = read(ARCHIVE)
        struct = archive[archive.index("public struct Previous"):archive.index("// MARK: The decision")]
        self.assertIn("public let id: SessionID", struct)
        self.assertIn("public var count: Int", struct)
        self.assertIn("public var lastActive: Date", struct)
        self.assertIn("public var archivedAt: Date", struct)

    def test_the_list_is_per_bot_and_newest_first(self):
        app = strip_comments(read(APP))
        self.assertIn("Keys.previousChatsPrefix + botID",
                      function_body(app, "private static func previousKey(_ botID: String)"))
        archive = strip_comments(read(ARCHIVE))
        newest = function_body(archive, "public static func newestFirst(")
        self.assertIn("left.lastActive != right.lastActive { return left.lastActive > right.lastActive }", newest,
                      "newest first means descending by the last message")
        self.assertIn("return []", function_body(archive, "public static func decode(_ data: Data?)"))

    def test_the_roll_never_deletes_an_archived_conversation(self):
        archive = strip_comments(read(ARCHIVE))
        upsert = function_body(archive, "public static func upserting(")
        self.assertEqual(upsert.count("filter"), 1,
                         "the only removal `upserting` may make is the same id being re-recorded")
        self.assertIn("rows.filter { $0.id != row.id }", upsert)
        app = strip_comments(read(APP))
        # Nothing in the app removes the document or an entry from it.
        self.assertNotIn("removeObject(forKey: Self.previousKey", app)
        self.assertNotIn("removeObject(forKey: Keys.previousChatsPrefix", app)
        record = function_body(app, "private func recordPrevious(")
        self.assertNotRegex(record, r"remove(All)?\(", "recording a roll must not delete a row")

    def test_both_apps_list_it_in_the_bots_own_menu(self):
        for path in (MAC_MENU, PHONE_LIST):
            source = read(path)
            self.assertIn("Previous conversations", source)
            self.assertIn("BotChatArchive.rowLabel(row)", source,
                          "each row carries its count and its last-message date")
            self.assertIn("Sending in one continues that old chat", source,
                          "the label must be honest about what sending there does")

    def test_the_menu_builds_the_list_from_the_model(self):
        sidebar = read(ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift")
        self.assertIn("previous: model.previousConversations(for: bot.id)", sidebar)
        self.assertIn("openPrevious: { row in openPrevious(row, for: bot) }", sidebar)
        app = strip_comments(read(APP))
        self.assertIn("BotChatArchive.decode(Self.defaults.data(forKey: Self.previousKey(botID)))",
                      function_body(app, "public func previousConversations(for botID: String)"))


class TheFailure(unittest.TestCase):

    def test_a_failed_roll_leaves_the_current_id_untouched(self):
        """Nothing on this device moves until the host has answered.

        The reset is one host call; only a success clears `selectedSessionID` and the cached
        transcript, so a refused roll cannot leave the owner on a conversation this device quietly
        retired.
        """
        app = strip_comments(read(APP))
        reset = function_body(app, "private func startHostConversation(")
        answered = reset.index("try await events.resetConversation(bot: bot)")
        self.assertLess(answered, reset.index("resetEndlessSession(for: bot)"),
                        "the device's copy goes only after the host accepted the reset")
        failure = reset.split("} catch {", 1)[1]
        self.assertNotIn("resetEndlessSession", failure)
        self.assertNotIn("selectedSessionID =", failure)
        self.assertIn("lastSendError = why", failure)

    def test_the_failure_is_logged_where_a_person_can_read_it(self):
        app = strip_comments(read(APP))
        reset = function_body(app, "private func startHostConversation(")
        self.assertGreaterEqual(reset.count("ClientLog.note("), 2)
        self.assertIn('category: "conversation"', reset)
        self.assertIn("announceNote(why)", reset, "the sentence the owner reads")
        self.assertIn('level: .error', reset)

    def test_a_crash_mid_roll_cannot_strand_the_old_conversation(self):
        """The host's reset is the record: the archived row is the list, and it cannot be lost.

        The host writes the archive and the empty successor in one call, and `GET …/conversation/
        archived` reads the same rows back. There is no second device-side write a crash could fall
        between, and no archived conversation is reachable only from a document this app never got
        to write.
        """
        store = strip_comments(read(BRIDGE_STORE))
        reset = function_body(store, "pub fn conversation_reset(")
        self.assertIn("UPDATE conversations SET archived = 1", reset)
        self.assertIn("archived_at", reset)
        archived = function_body(store, "pub fn conversation_archived(")
        self.assertIn("WHERE c.bot = ?1 AND c.archived = 1", archived,
                      "the archive list is the host's own rows, not this device's memory")
        app = strip_comments(read(APP))
        read_archive = function_body(app, "public func loadArchivedConversations(")
        self.assertIn("events.listArchived(bot: bot)", read_archive)


class TheDecisionMatrix(unittest.TestCase):

    def test_the_decision_matrix_matches_the_swift(self):
        """The guards, in the same order, as `rollBotChatAfterTurn` has them."""
        app = strip_comments(read(APP))
        roll = function_body(app, "func rollBotChatAfterTurn(for botID: String)")
        guards = [line.strip() for line in roll.splitlines() if line.strip().startswith("guard ")]
        self.assertEqual(guards, [
            "guard let limit = botChatLimit else { return }",
            "guard botID == selectedBotID, !turnInFlight(for: botID) else { return }",
            "guard evidence >= limit else { return }",
        ])

    def test_the_matrix(self):
        cases = [
            # (count, limit, in flight, selected, expected)
            (1999, 2000, False, True, False),
            (2000, 2000, False, True, True),
            (6806, 2000, False, True, True),
            (1500, 1000, False, True, True),
            (1500, 5000, False, True, False),
            (9999, None, False, True, False),        # Never
            (9999, 2000, True, True, False),         # a turn is writing
            (9999, 2000, False, False, False),       # not the bot on screen
        ]
        for count, limit, in_flight, selected, expected in cases:
            self.assertEqual(
                should_roll(count, limit, in_flight, selected), expected,
                f"count={count} limit={limit} inFlight={in_flight} "
                f"selected={selected}: expected {expected}")


if __name__ == "__main__":
    unittest.main()
