"""The chat header has no fade, guarded from the source text.

The shared `ConversationHeaderFade` layer was removed after repeated attempts failed to make the
top-bar fade read well. Neither app can be built on the Linux host that runs this suite, so the
removal is pinned here:

* **nothing mounted** — the Mac transcript, the phone screen and the shared room view draw no
  decorative layer over the transcript;
* **no leftover recipe** — the fade source file and its header fade tokens are gone;
* **controls survive** — the Mac pill, the phone pill and the room find field stay intact;
* **release metadata** — app 0.1.784 is the current published build; the docs and changelog
  prepare 0.1.785 without claiming it has shipped, and the published host version stays
  independent of it.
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
        self.assertIn(".padding(.top, Geometry.roomHeaderFade + 12)", room)
        self.assertIn("private var roster: some View", room)


class TheNextNativeReleaseIsPrepared(unittest.TestCase):
    CURRENT_VERSION = "0.1.784"
    CURRENT_BUILD = "784"
    VERSION = "0.1.785"
    BUILD = "785"

    def test_the_changelog_names_the_release(self) -> None:
        changelog = read(ROOT / "CHANGELOG.md")
        self.assertIn(f"## {self.VERSION}", changelog)
        section = changelog.split(f"## {self.VERSION}", 1)[1].split("\n## ", 1)[0]
        self.assertIn("fade", section.lower())
        self.assertIn("macOS and iOS", section)

    def test_the_release_docs_agree_on_the_pair(self) -> None:
        current = f"{self.CURRENT_VERSION} (build {self.CURRENT_BUILD})"
        expected = f"{self.VERSION} (build {self.BUILD})"
        for relative in ("docs/APPS.md", "docs/INSTALL.md"):
            text = read(ROOT / relative)
            self.assertIn(current, text, f"{relative} does not name current app {current}")
            self.assertIn(expected, text, f"{relative} does not name next app {expected}")

        readme = read(ROOT / "README.md")
        self.assertIn(f"`{self.CURRENT_VERSION}` (build `{self.CURRENT_BUILD}`)", readme)
        self.assertIn(f"`{self.VERSION}` (build `{self.BUILD}`)", readme)

    def test_the_host_version_is_not_part_of_the_app_patch(self) -> None:
        for relative in ("docs/APPS.md", "docs/INSTALL.md", "README.md"):
            text = read(ROOT / relative)
            self.assertIn("0.11.48", text, f"{relative} lost the published host version")
            self.assertNotIn("0.11.780", text, f"{relative} folded the app patch into the host")
            self.assertNotIn("0.11.781", text, f"{relative} folded the app patch into the host")

    def test_the_next_app_build_is_not_advertised_as_published(self) -> None:
        for relative in ("docs/APPS.md", "docs/INSTALL.md", "README.md"):
            text = read(ROOT / relative)
            self.assertNotIn("releases/tag/v0.1.785", text,
                             f"{relative} links the unpublished app build as a release")


if __name__ == "__main__":
    unittest.main()
