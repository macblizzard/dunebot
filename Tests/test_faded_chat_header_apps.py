"""The faded chat header, guarded from the source text.

Neither app can be built on the Linux host that runs this suite, so the parts that have silently
broken before are pinned here instead:

* **one recipe** — the material, the canvas-role tint, the dissolve and the Reduce Transparency
  fallback live in `ConversationHeaderFade`, not in a per-platform copy that can drift;
* **pointer transparency** — the layer is decoration, so it must never become a lid over the
  transcript: `allowsHitTesting(false)` is what keeps taps, drags and text selection on the rows;
* **both apps, both kinds of conversation** — the Mac's pane, the phone's screen and the shared
  room view all mount it, and their header controls stay above it in the same stack;
* **the release metadata** — app 0.1.780 is the current published build; the docs and changelog
  prepare 0.1.781 without claiming it has shipped, and the published host version stays independent
  of it.
"""

from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

FADE = ROOT / "Sources" / "DuneUI" / "ConversationHeaderFade.swift"
TOKENS = ROOT / "Sources" / "DuneUI" / "Tokens.swift"
MAC_PANE = ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationPane.swift"
MAC_TRANSCRIPT = ROOT / "Apps" / "DuneMac" / "Conversation" / "TranscriptScroll.swift"
IOS_SCREEN = ROOT / "Apps" / "DuneMobile" / "Views" / "ConversationScreen.swift"
ROOM = ROOT / "Sources" / "DuneUI" / "GroupChatViews.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


class TheGlassRecipeIsShared(unittest.TestCase):
    def setUp(self) -> None:
        self.source = read(FADE)

    def test_it_uses_the_platform_material_and_the_canvas_token(self) -> None:
        self.assertIn("Rectangle().fill(.ultraThinMaterial).opacity(materialOpacity)", self.source,
                      "the header is not backed by an attenuated material blur")
        self.assertIn("Tokens.canvas", self.source,
                      "the fade invented a colour instead of using the page role")
        self.assertNotIn("Color(hex:", self.source,
                         "the fade must not carry a palette of its own")

    def test_it_dissolves_instead_of_ending_at_an_edge(self) -> None:
        self.assertIn(".mask(dissolve)", self.source)
        self.assertIn("LinearGradient(stops:", self.source)
        self.assertIn("public var solidHeight: CGFloat", self.source)
        self.assertIn("solidHeight / max(height, 1)", self.source)
        self.assertIn(".init(color: .clear, location: 1)", self.source)

    def test_it_passes_touches_and_selection_through(self) -> None:
        self.assertIn(".allowsHitTesting(false)", self.source,
                      "the decorative layer would swallow taps meant for the transcript")
        self.assertIn(".accessibilityHidden(true)", self.source,
                      "VoiceOver would stop on decoration between the pill and the messages")

    def test_reduce_transparency_gets_an_opaque_theme_scrim(self) -> None:
        source = self.source
        self.assertIn("accessibilityReduceTransparency", source)
        branch = source.split("if reduceTransparency {", 1)[1].split("} else {", 1)[0]
        self.assertIn("tint", branch,
                      "Reduce Transparency has no readable fallback")
        self.assertNotIn("ultraThinMaterial", branch,
                         "the fallback still asks for the blur the person turned off")

    def test_the_dissolve_reaches_past_the_pill(self) -> None:
        tokens = read(TOKENS)
        self.assertIn("public static let chatHeaderFade: CGFloat = 76", tokens)
        self.assertIn("public static let roomHeaderFade: CGFloat = 36", tokens)
        self.assertIn("public static let headerFadeTail: CGFloat = 20", tokens)
        self.assertIn("height: CGFloat = Geometry.chatHeaderFade", self.source)

    def test_the_glass_is_attenuated_and_the_tint_stays_light(self) -> None:
        self.assertAlmostEqual(self._default_opacity("defaultMaterialOpacity"), 0.65)
        normal = self._default_opacity("defaultTintOpacity")
        increased = self._default_opacity("defaultIncreasedContrastTintOpacity")
        self.assertAlmostEqual(normal, 0.08,
                               msg="the ordinary canvas wash must be much lighter than 0.18")
        self.assertAlmostEqual(increased, 0.22,
                               msg="Increase Contrast must be lighter than the heavy 0.48 tint")
        self.assertGreater(increased, normal,
                           "Increase Contrast must remain distinct from the ordinary wash")
        self.assertIn("public var materialOpacity: Double", self.source)
        self.assertIn("public var tintOpacity: Double", self.source)
        self.assertIn("public var increasedContrastTintOpacity: Double", self.source)
        self.assertIn("materialOpacity: Double = ConversationHeaderFade.defaultMaterialOpacity",
                      self.source)
        self.assertIn("tintOpacity: Double = ConversationHeaderFade.defaultTintOpacity", self.source)
        self.assertIn(
            "increasedContrastTintOpacity: Double = ConversationHeaderFade.defaultIncreasedContrastTintOpacity",
            self.source)
        self.assertIn(
            "tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)",
            self.source)

    def _default_opacity(self, name: str) -> float:
        match = re.search(rf"public static let {name}: Double = ([0-9.]+)", self.source)
        self.assertIsNotNone(match, f"{name} is missing from the fade recipe")
        assert match is not None
        return float(match.group(1))


class BothNativeConversationsMountIt(unittest.TestCase):
    def test_the_mac_layers_it_between_transcript_and_header(self) -> None:
        transcript = read(MAC_TRANSCRIPT)
        # The search field is a control, not something for the decorative layer to wash over.
        search = transcript.index("                searchRow\n")
        # The fade is mounted only while the search bar is closed, after the search row. Its
        # geometry follows ConversationHeader's full row plus the 6 pt inset, then dissolves for
        # headerFadeTail below the controls.
        fade = re.search(
            r"if !search\.isOpen\s*\{\s*(?://[^\n]*\n\s*)*"
            r"ConversationHeaderFade\s*\((?P<args>[^)]*)\)",
            transcript,
        )
        self.assertIsNotNone(fade, "search results would be washed out by the header glass")
        assert fade is not None
        self.assertLess(search, fade.start(), "an open search field would sit under the glass")
        self.assertEqual(transcript.count("ConversationHeaderFade("), 1,
                         "the decorative fade must be mounted once")
        args = " ".join(fade.group("args").split())
        self.assertRegex(args, r"\bheight:\s*Geometry\.chatHeader\s*\+\s*6\s*\+\s*Geometry\.headerFadeTail\b")
        self.assertRegex(args, r"\bsolidHeight:\s*Geometry\.chatHeader\s*\+\s*6\b")
        pane = read(MAC_PANE)
        self.assertIn("ConversationHeader(model: model, store: store)", pane)

    def test_the_phone_screen_layers_it_under_the_floating_controls(self) -> None:
        source = read(IOS_SCREEN)
        floating = source[source.index("private var floatingTop: some View"):
                          source.index("private var pill: some View")]
        self.assertIn(".background(alignment: .top)", floating)
        self.assertIn("height: proxy.size.height + Geometry.headerFadeTail", floating)
        self.assertIn("solidHeight: proxy.size.height", floating)
        self.assertNotIn(".overlay(alignment: .top) { ConversationHeaderFade() }", source,
                         "a fixed veil would stop short when search or status rows appear")

    def test_the_room_view_uses_the_same_dissolve(self) -> None:
        source = read(ROOM)
        core = source.index("private var core: some View")
        roster = source.index("                roster\n", core)
        fade = source.index("ConversationHeaderFade(", roster)
        roster_declaration = source.index("private var roster: some View", fade)
        self.assertIn("height: proxy.size.height + Geometry.headerFadeTail", source[fade:])
        self.assertLess(roster, fade)
        self.assertIn(".background(alignment: .top)", source[roster:fade])
        self.assertIn(".foregroundStyle(Tokens.textSecondary)", source[roster_declaration:],
                      "member labels need strong contrast over the glass")
        self.assertIn(".padding(.top, Geometry.roomHeaderFade + 12)", source,
                      "the first row must clear the floating roster inside the scroll view")


class TheHeaderControlsSurvive(unittest.TestCase):
    def test_the_mac_pill_and_its_identifier_are_untouched(self) -> None:
        header = read(ROOT / "Apps" / "DuneMac" / "Conversation" / "ConversationHeader.swift")
        self.assertIn('accessibilityIdentifier("botPanelButton")', header)
        self.assertIn("store.toggleBotPanel()", header)

    def test_the_phone_pill_and_its_identifier_are_untouched(self) -> None:
        screen = read(IOS_SCREEN)
        self.assertIn('accessibilityIdentifier("chatDrawerButton")', screen)
        self.assertIn("showDrawer.toggle()", screen)

    def test_the_room_find_field_still_belongs_to_the_header(self) -> None:
        room = read(ROOM)
        find = room.index('TextField("Find in this group chat"')
        fade = room.index("ConversationHeaderFade(")
        self.assertIn("height: proxy.size.height + Geometry.headerFadeTail", room[fade:])
        self.assertLess(find, fade, "the find field fell under the decorative layer")


class TheNextNativeReleaseIsPrepared(unittest.TestCase):
    CURRENT_VERSION = "0.1.780"
    CURRENT_BUILD = "780"
    VERSION = "0.1.781"
    BUILD = "781"

    def test_the_changelog_names_the_release(self) -> None:
        changelog = read(ROOT / "CHANGELOG.md")
        self.assertIn(f"## {self.VERSION}", changelog)
        section = changelog.split(f"## {self.VERSION}", 1)[1].split("\n## ", 1)[0]
        self.assertIn("glass", section.lower())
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
            self.assertNotIn("releases/tag/v0.1.781", text,
                             f"{relative} links the unpublished app build as a release")


if __name__ == "__main__":
    unittest.main()
