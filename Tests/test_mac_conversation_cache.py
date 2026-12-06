"""The conversation cache paints a chat and never hides what the host has written.

Returning to a chat used to trust a snapshot taken inside a freshness window and skip the host read,
so a reply that arrived while the app was elsewhere could be missing from the thread until a later
sweep forced a re-read. The one-conversation host has no such skip to get wrong: `restoreConversation`
paints the snapshot, and the open always reads the host's transcript afterwards, in place.

What still has to hold is that every cache decision is legible: capture, miss, restore and the
painted-before-the-read each say what happened under category "cache", because a build that stayed
silent could not be diagnosed from a report.
"""

import pathlib
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text()


class TheCacheDecisionsAreLogged(unittest.TestCase):
    def test_every_decision_is_logged_for_the_next_report(self) -> None:
        for line in ('"cached \\(transcript.count) rows for',
                     '"no cached conversation for',
                     '"restored \\(snapshot.entries.count) cached rows for',
                     '"painted \\(cached.entries.count) cached rows before the resume"'):
            self.assertIn(line, MODEL, line)
        self.assertGreaterEqual(MODEL.count('category: "cache"'), 4)
