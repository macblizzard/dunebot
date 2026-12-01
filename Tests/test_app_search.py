"""The home screen's search: one filter, two apps, and the answer it must give.

The report was *"typing in the bot/conversation search on the home screen filters nothing, on both
Mac and iPhone"*. What was there answered less than it claimed:

* both lists matched **name and id** — and each kept its own copy of the two lines;
* neither matched a **last message**, though that line is drawn on the row being searched;
* `localizedCaseInsensitiveContains` is **diacritic-sensitive**, so `cafe` did not find `café`;
* group chats disappeared the moment anyone typed, and the Mac's conversation picker had no field at
  all.

`Sources/DuneAppKit/AppSearch.swift` is now the single rule, folded through
`ConversationSearch.folded` (case-, diacritic- and width-insensitive, `en_US_POSIX`, whitespace
collapsed). The predicate below is a mirror of it, so the rules are *tested* here rather than merely
described, and the call-site guards prove both apps actually use it.
"""

from __future__ import annotations

import re
import unicodedata
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APP_SEARCH = ROOT / "Sources" / "DuneAppKit" / "AppSearch.swift"
SIDEBAR_SEARCH = ROOT / "Sources" / "DuneAppKit" / "SidebarSearch.swift"
CONVERSATION_SEARCH = ROOT / "Sources" / "DuneKit" / "ConversationSearch.swift"
MAC_LIST = ROOT / "Apps" / "DuneMac" / "Sidebar" / "SidebarBotList.swift"
MAC_PANEL = ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSidebarView.swift"
MAC_SESSIONS = ROOT / "Apps" / "DuneMac" / "Sidebar" / "BotSessionsSheet.swift"
IOS_LIST = ROOT / "Apps" / "DuneMobile" / "Views" / "BotListScreen.swift"
IOS_SESSIONS = ROOT / "Apps" / "DuneMobile" / "Views" / "BotSessionsSheet.swift"

APP_SEARCH_SOURCE = APP_SEARCH.read_text(encoding="utf-8")
CONVERSATION_SOURCE = CONVERSATION_SEARCH.read_text(encoding="utf-8")


def _code(source: str) -> str:
    """The file with its `//` line comments removed.

    Doc comments are where this repo names the rule it replaced, so a `not in` assertion against the
    whole file would fail on the explanation rather than on the code.
    """
    return "\n".join(line.split("//", 1)[0] for line in source.splitlines())


# --------------------------------------------------------------------------------------------
# The mirror of `AppSearch`, which is `ConversationSearch.folded` plus the field lists.
# --------------------------------------------------------------------------------------------

def folded(text: str) -> str:
    """Case-, diacritic- and width-insensitive, runs of whitespace collapsed to one space.

    The ASCII fast path matches `ConversationSearch.folded`; the Unicode path normalises to NFD and
    drops the combining marks, which is what makes `café` answer `cafe` and `CAFÉ` too.
    """
    if all(ord(character) < 128 for character in text):
        lowered = text.lower()
    else:
        decomposed = unicodedata.normalize("NFD", text)
        stripped = "".join(c for c in decomposed if not unicodedata.combining(c))
        lowered = unicodedata.normalize("NFKD", stripped).casefold()
    return " ".join(lowered.split())


def matches(query: str, haystacks) -> bool:
    """`AppSearch.matches(query:any:)`: an inactive query is not a filter, it is false."""
    needle = folded(query)
    if not needle:
        return False
    return any(needle in folded(text) for text in haystacks if text)


def bot(name: str, ident: str, last_message: str | None = None) -> dict:
    return {"displayName": name, "id": ident, "lastMessage": last_message}


def matches_bot(record: dict, query: str) -> bool:
    return matches(query, [record["displayName"], record["id"], record["lastMessage"]])


def matches_room(title: str, last_speaker: str | None, last_text: str | None, query: str) -> bool:
    return matches(query, [title, last_speaker, last_text])


def matches_session(title: str, preview: str | None, query: str) -> bool:
    return matches(query, [title, preview])


def empty_state(query: str) -> str | None:
    needle = query.strip()
    return f"Nothing matches \u201c{needle}\u201d" if needle else None


# --------------------------------------------------------------------------------------------


class ThePredicateFoldsCaseAndAccents(unittest.TestCase):
    """`cafe` finds `café`, `CAFÉ` finds `cafe`, and neither depends on the device's language."""

    def test_accents_are_folded_both_ways(self) -> None:
        self.assertEqual(folded("Café"), "cafe")
        self.assertEqual(folded("CAFÉ"), "cafe")
        self.assertEqual(folded("cafe"), "cafe")

    def test_a_typed_accent_and_an_unaccented_letter_are_the_same_query(self) -> None:
        self.assertTrue(matches("cafe", ["Le Café"]))
        self.assertTrue(matches("café", ["Le Cafe"]))
        self.assertTrue(matches("CAFÉ", ["le cafe"]))

    def test_case_is_folded(self) -> None:
        self.assertTrue(matches("VAULT", ["the vault key is rotated"]))
        self.assertTrue(matches("vault", ["THE VAULT KEY IS ROTATED"]))

    def test_whitespace_inside_the_phrase_is_collapsed(self) -> None:
        # A row wrapped by the renderer answers the phrase as it was typed.
        self.assertTrue(matches("vault   holds", ["the vault holds the key"]))
        self.assertEqual(folded("  a   b  "), "a b")

    def test_a_leftover_accent_insensitive_does_not_fix_a_non_ascii_query(self) -> None:
        # `localizedCaseInsensitiveContains` — the rule this replaces — answers False here, which is
        # the bug: the same list said "nothing matches" to a query that is on the row.
        self.assertFalse("café".lower() in "le cafe")
        self.assertTrue(matches("café", ["Le Cafe"]))

    def test_the_only_fold_is_the_one_the_in_chat_search_uses(self) -> None:
        # Two folds would be two answers; `AppSearch` delegates rather than re-implementing.
        self.assertIn("ConversationSearch.folded(text)", APP_SEARCH_SOURCE)
        self.assertIn("let needle = folded(query)", APP_SEARCH_SOURCE)
        self.assertIn('Locale(identifier: "en_US_POSIX")', CONVERSATION_SOURCE,
                      "case folding must not depend on whose device is typing")
        # No second case-insensitive rule in the *code* (the doc comment names the one it replaces).
        self.assertNotIn("localizedCaseInsensitiveContains", _code(APP_SEARCH_SOURCE))


class ABotMatchesItsNameIdAndLastMessage(unittest.TestCase):
    def test_the_display_name_matches(self) -> None:
        self.assertTrue(matches_bot(bot("Assistant", "assistant"), "assist"))

    def test_the_id_matches_even_when_the_name_does_not(self) -> None:
        self.assertTrue(matches_bot(bot("Ops Lead", "ops-team"), "ops-team"))
        self.assertTrue(matches_bot(bot("Ops Lead", "ops-team"), "TEAM"))

    def test_the_last_message_matches(self) -> None:
        # The line is drawn on the row, so it is part of what the row is.
        record = bot("Assistant", "assistant", "the vault key is rotated")
        self.assertTrue(matches_bot(record, "vault"))
        self.assertTrue(matches_bot(record, "rotated"))

    def test_a_bot_with_no_last_message_is_still_matched_by_its_name(self) -> None:
        record = bot("Assistant", "assistant", None)
        self.assertTrue(matches_bot(record, "assistant"))
        self.assertFalse(matches_bot(record, "vault"), "nil is not a candidate, and not a crash")

    def test_a_bot_that_matches_nothing_is_not_returned(self) -> None:
        record = bot("Assistant", "assistant", "hello")
        self.assertFalse(matches_bot(record, "zebra"))

    def test_an_empty_query_is_not_a_filter(self) -> None:
        # Empty means "the unfiltered roster", never "nothing matches".
        for query in ("", "   ", "\n\t"):
            with self.subTest(query=query):
                self.assertFalse(matches(query, ["anything"]))
                self.assertIsNone(empty_state(query))


class AConversationMatchesItsTitleAndText(unittest.TestCase):
    def test_a_group_chat_matches_its_name(self) -> None:
        self.assertTrue(matches_room("Release train", "assistant", "shipped", "release"))

    def test_a_group_chat_matches_its_last_line(self) -> None:
        self.assertTrue(matches_room("Release train", "assistant", "shipped 0.1.715", "0.1.715"))

    def test_a_group_chat_matches_who_spoke_last(self) -> None:
        self.assertTrue(matches_room("Release train", "Aria", "shipped", "aria"))

    def test_a_picker_conversation_matches_its_title(self) -> None:
        self.assertTrue(matches_session("Routine: nightly backup", "done", "backup"))

    def test_a_picker_conversation_matches_its_preview(self) -> None:
        self.assertTrue(matches_session("Untitled", "the vault key is rotated", "vault"))


class TheEmptyStateNamesThePhrase(unittest.TestCase):
    def test_it_quotes_what_was_searched(self) -> None:
        self.assertEqual(empty_state("zebra"), "Nothing matches \u201czebra\u201d")

    def test_it_quotes_the_phrase_with_its_edges_trimmed(self) -> None:
        self.assertEqual(empty_state("  zebra  "), "Nothing matches \u201czebra\u201d")

    def test_there_is_no_empty_state_without_a_query(self) -> None:
        self.assertIsNone(empty_state(""))

    def test_the_swift_says_it_once(self) -> None:
        self.assertIn('return "Nothing matches \u201c\\(needle)\u201d"', APP_SEARCH_SOURCE)
        self.assertIn("public static func emptyState(query: String) -> String?", APP_SEARCH_SOURCE)


class BothAppsCallTheOneImplementation(unittest.TestCase):
    """Requirement: one implementation in `Sources/DuneAppKit`, used by both apps."""

    def test_the_mac_panel_filters_bots_through_it_with_the_last_message(self) -> None:
        source = MAC_LIST.read_text(encoding="utf-8")
        self.assertIn("SidebarSearch.matches(bot, query: trimmedQuery, "
                      "lastMessage: model.botPreviews[bot.id])", source)
        panel = MAC_PANEL.read_text(encoding="utf-8")
        self.assertIn("lastMessage: model.botPreviews[$0.id]", panel,
                      "the keyboard's walk must match the same set the rows draw")

    def test_the_mac_panel_filters_rooms_through_it(self) -> None:
        source = MAC_LIST.read_text(encoding="utf-8")
        self.assertIn("AppSearch.rooms(model.rooms, query: trimmedQuery)", source)
        self.assertNotIn("isSearching ? [] : model.rooms", source,
                         "a search must not make a group chat unreachable")

    def test_the_phone_list_filters_bots_and_rooms_through_it(self) -> None:
        source = IOS_LIST.read_text(encoding="utf-8")
        self.assertIn("AppSearch.bots(model.orderedBots, query: trimmedQuery) "
                      "{ model.botPreviews[$0.id] }", source)
        self.assertIn("AppSearch.rooms(model.rooms, query: trimmedQuery)", source)
        # The hand-rolled name/id predicate is gone, not merely shadowed.
        self.assertNotIn("bot.displayName.localizedCaseInsensitiveContains(trimmedQuery)", source)
        self.assertIn("ForEach(filtered) { bot in row(for: bot) }", source,
                      "the rows the list draws are the filtered ones")

    def test_both_conversation_pickers_filter_through_it(self) -> None:
        for name, path in (("macOS", MAC_SESSIONS), ("iOS", IOS_SESSIONS)):
            with self.subTest(platform=name):
                source = path.read_text(encoding="utf-8")
                self.assertIn("AppSearch.sessions(rows, query: query)", source)
                self.assertIn("ForEach(filtered)", source)

    def test_the_sidebar_rule_delegates_rather_than_repeating_itself(self) -> None:
        source = SIDEBAR_SEARCH.read_text(encoding="utf-8")
        self.assertIn("AppSearch.matches(bot: bot, lastMessage: lastMessage, query: needle)", source)
        self.assertNotIn("localizedCaseInsensitiveContains", source)

    def test_nothing_else_in_the_apps_keeps_a_second_bot_filter(self) -> None:
        for path in (MAC_LIST, IOS_LIST, MAC_PANEL):
            with self.subTest(path=str(path.relative_to(ROOT))):
                self.assertNotIn("localizedCaseInsensitiveContains",
                                 path.read_text(encoding="utf-8"))


class BothAppsSayNothingMatches(unittest.TestCase):
    def test_the_phone_prints_the_shared_sentence(self) -> None:
        source = IOS_LIST.read_text(encoding="utf-8")
        self.assertIn("AppSearch.emptyState(query: trimmedQuery)", source)
        self.assertIn("AppSearch.emptyStateDetail(query: trimmedQuery)", source)
        # …and only when nothing at all answered, never while the host is still thinking.
        self.assertIn("&& !model.searchRunning", source)

    def test_the_mac_panel_prints_the_same_sentence(self) -> None:
        source = MAC_LIST.read_text(encoding="utf-8")
        self.assertIn("AppSearch.emptyState(query: trimmedQuery)", source)
        self.assertIn("AppSearch.emptyStateDetail(query: trimmedQuery)", source)

    def test_both_pickers_print_it_too(self) -> None:
        for name, path in (("macOS", MAC_SESSIONS), ("iOS", IOS_SESSIONS)):
            with self.subTest(platform=name):
                self.assertIn("AppSearch.emptyState(query: query)",
                              path.read_text(encoding="utf-8"))


class TheFilterAnswersAsYouType(unittest.TestCase):
    """No debounce and no host round trip on the local half: the first character filters."""

    def test_one_character_already_filters_the_local_lists(self) -> None:
        self.assertTrue(matches_bot(bot("Assistant", "assistant"), "a"))
        self.assertTrue(matches_room("Ops", None, None, "o"))
        self.assertEqual(empty_state("a"), "Nothing matches \u201ca\u201d")

    def test_the_remote_half_waits_for_the_hosts_own_floor(self) -> None:
        # The host's `MIN_QUERY` is two; below it nothing is asked, and the list must not report a
        # searched-and-empty result for a phrase nobody was asked about.
        self.assertIn("public static let minimumRemoteQuery = 2", APP_SEARCH_SOURCE)
        self.assertIn("public static let minimumQuery = 2",
                      SIDEBAR_SEARCH.read_text(encoding="utf-8"))


if __name__ == "__main__":  # pragma: no cover
    unittest.main()
