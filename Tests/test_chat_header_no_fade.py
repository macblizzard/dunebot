"""The chat header has no fade, guarded from the source text.

The shared `ConversationHeaderFade` layer was removed after repeated attempts failed to make the
top-bar fade read well. Neither app can be built on the Linux host that runs this suite, so the
removal is pinned here:

* **nothing mounted** — the Mac transcript, the phone screen and the shared room view draw no
  decorative layer over the transcript;
* **no leftover recipe** — the fade source file and its header fade tokens are gone;
* **controls survive** — the Mac pill, the phone pill and the room find field stay intact;
* **release metadata** — app 0.1.876 and host 0.11.75 are the current published builds; the docs
  and README name the same pair, and the host version stays independent of the app patch.
"""

from __future__ import annotations

import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

FADE = ROOT / "Sources" / "DuneUI" / "ConversationHeaderFade.swift"
TOKENS = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
MAC_TRANSCRIPT = ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptScroll.swift"
IOS_SCREEN = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
ROOM = ROOT / "Sources" / "DuneUI" / "GroupChatViews.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheFadeIsGone(unittest.TestCase):
    def test_the_shared_layer_and_its_tokens_are_deleted(self) -> None:
        self.assertFalse(FADE.exists(), "the header fade layer is still in the tree")
        tokens = read(TOKENS)
        self.assertNotIn("chatHeaderFade", tokens)
        self.assertNotIn("headerFadeTail", tokens)

    def test_neither_app_nor_the_room_mounts_a_fade(self) -> None:
        for path in (MAC_TRANSCRIPT, IOS_SCREEN, ROOM):
            source = read(path)
            self.assertNotIn("ConversationHeaderFade", source, f"{path.name} still mounts the fade")
            self.assertNotIn("headerFadeTail", source, f"{path.name} still sizes a fade tail")


class TheHeaderControlsSurvive(unittest.TestCase):
    def test_the_mac_pill_and_its_identifier_are_untouched(self) -> None:
        header = read(ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift")
        self.assertIn('accessibilityIdentifier("botPanelButton")', header)
        self.assertIn("store.toggleBotPanel()", header)

    def test_the_phone_pill_and_its_identifier_are_untouched(self) -> None:
        screen = read(IOS_SCREEN)
        self.assertIn('accessibilityIdentifier("chatDrawerButton")', screen)
        self.assertIn("showDrawer.toggle()", screen)

    def test_the_room_roster_and_first_row_clearance_are_untouched(self) -> None:
        room = read(ROOM)
        self.assertIn('TextField("Find in this group chat"', room)
        self.assertIn(".padding(.top, usesNativeRoomEdge ? 8 : Geometry.roomHeaderFade + 12)", room)
        self.assertIn("private var roster: some View", room)


class ThePublishedReleaseIsNamed(unittest.TestCase):
    CURRENT_VERSION = "0.1.876"
    CURRENT_BUILD = "876"
    HOST_VERSION = "0.11.75"

    def test_the_changelog_names_the_release(self) -> None:
        changelog = read(ROOT / "CHANGELOG.md")
        self.assertIn(f"## {self.CURRENT_VERSION}", changelog)

    def test_the_release_docs_agree_on_the_pair(self) -> None:
        current = f"{self.CURRENT_VERSION} (build {self.CURRENT_BUILD})"
        for relative in ("docs/APPS.md", "docs/INSTALL.md"):
            text = read(ROOT / relative)
            self.assertIn(current, text, f"{relative} does not name current app {current}")
        readme = read(ROOT / "README.md")
        self.assertIn(f"`{self.CURRENT_VERSION}` (build `{self.CURRENT_BUILD}`)", readme)

    def test_the_host_version_is_not_part_of_the_app_patch(self) -> None:
        for relative in ("docs/APPS.md", "docs/INSTALL.md", "README.md"):
            text = read(ROOT / relative)
            self.assertIn(self.HOST_VERSION, text, f"{relative} lost the published host version")
            self.assertNotIn("0.11.848", text, f"{relative} folded the app patch into the host")

    def test_the_published_app_release_is_linked(self) -> None:
        for relative in ("docs/APPS.md", "docs/INSTALL.md", "README.md"):
            self.assertIn(f"releases/tag/v{self.CURRENT_VERSION}", read(ROOT / relative))


if __name__ == "__main__":
    unittest.main()
