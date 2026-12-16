"""The faded chat header, guarded from the source text.

Neither app can be built on the Linux host that runs this suite, so the parts that have silently
broken before are pinned here instead:

* **one recipe** — the thin material, the canvas-role wash and the smooth dissolve live in
  `ConversationHeaderFade`, not in a per-platform copy that can drift: text behind the pill stays
  faintly visible through dark glass rather than being hidden by an opaque fade;
* **pointer transparency** — the layer is decoration, so it must never become a lid over the
  transcript: `allowsHitTesting(false)` is what keeps taps, drags and text selection on the rows;
* **both apps, both kinds of conversation** — the Mac's pane, the phone's screen and the shared
  room view all mount it, and their header controls stay above it in the same stack;
* **the release metadata** — app 0.1.783 is the current published build; the docs and changelog
  prepare 0.1.784 without claiming it has shipped, and the published host version stays independent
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

    def test_it_combines_a_material_blur_with_a_canvas_wash(self) -> None:
        self.assertIn("Rectangle().fill(.ultraThinMaterial)", self.source,
                      "the header no longer blurs text passing behind the pill")
        self.assertIn("tint: Color = Tokens.canvas", self.source,
                      "the wash invented a colour instead of using the page role")
        self.assertIn("tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)",
                      self.source,
                      "the canvas wash must darken the material back toward the page colour")
        self.assertNotIn("Color(hex:", self.source,
                         "the fade must not carry a palette of its own")

    def test_the_blur_keeps_its_strength_through_the_fade_tail(self) -> None:
        self.assertIn("Rectangle().fill(.ultraThinMaterial)\n                    .mask(blurDissolve)",
                      self.source,
                      "masking the material with the wash's dissolve turns the header into a plain fade")
        self.assertIn("tint.opacity(contrast == .increased ? increasedContrastTintOpacity : tintOpacity)\n                    .mask(dissolve)",
                      self.source,
                      "only the canvas wash should dissolve; the blur must stay under it")
        self.assertIn("public static let blurFalloff: CGFloat = 24", self.source)
        self.assertIn("height - falloff", self.source,
                      "the blur must stay full strength until its short falloff at the tail's end")
        self.assertNotIn(".frame(height: height)\n        .mask(dissolve)", self.source,
                         "the whole stack is masked again, so sharp rows bleed through the blur")

    def test_it_dissolves_instead_of_ending_at_an_edge(self) -> None:
        self.assertIn(".mask(dissolve)", self.source)
        self.assertIn("LinearGradient(stops:", self.source)
        self.assertIn("public var solidHeight: CGFloat", self.source)
        self.assertIn("solidHeight / max(height, 1)", self.source)
        self.assertIn(".init(color: .clear, location: 1)", self.source)
        self.assertGreaterEqual(self.source.count(".init(color: .black"), 6,
                                "the fade needs enough stops to read as a smooth gradient")

    def test_it_passes_touches_and_selection_through(self) -> None:
        self.assertIn(".allowsHitTesting(false)", self.source,
                      "the decorative layer would swallow taps meant for the transcript")
        self.assertIn(".accessibilityHidden(true)", self.source,
                      "VoiceOver would stop on decoration between the pill and the messages")

    def test_the_fade_has_a_long_tail_below_the_controls(self) -> None:
        self.assertIn("let fade = 1 - solidLocation", self.source)
        for stop in ("fade * 0.18", "fade * 0.40", "fade * 0.62", "fade * 0.80", "fade * 0.93"):
            self.assertIn(stop, self.source,
                          "the dissolve collapsed back to a short border fade")

    def test_the_dissolve_reaches_past_the_pill(self) -> None:
        tokens = read(TOKENS)
        self.assertIn("public static let chatHeaderFade: CGFloat = 76", tokens)
        self.assertIn("public static let roomHeaderFade: CGFloat = 36", tokens)
        self.assertIn("public static let headerFadeTail: CGFloat = 64", tokens,
                      "the fade tail must be long enough to read as a gradient")
        self.assertIn("height: CGFloat = Geometry.chatHeaderFade", self.source)

    def test_reduce_transparency_gets_an_opaque_theme_scrim(self) -> None:
        source = self.source
        self.assertIn("accessibilityReduceTransparency", source)
        branch = source.split("if reduceTransparency {", 1)[1].split("} else {", 1)[0]
        self.assertIn("tint", branch,
                      "Reduce Transparency has no readable fallback")
        self.assertNotIn("ultraThinMaterial", branch,
                         "the fallback still asks for the blur the person turned off")
        self.assertIn("if reduceTransparency {", source,
                      "the material must respect the system Reduce Transparency switch")

    def test_the_wash_keeps_text_faintly_visible_but_dark(self) -> None:
        normal = self._default_opacity("defaultTintOpacity")
        increased = self._default_opacity("defaultIncreasedContrastTintOpacity")
        self.assertAlmostEqual(normal, 0.72,
                               msg="the dark wash must keep the material close to the canvas")
        self.assertAlmostEqual(increased, 0.86,
                               msg="Increase Contrast must darken the glass further")
        self.assertGreater(increased, normal,
                           "Increase Contrast must remain distinct from the ordinary wash")
        self.assertLess(normal, 1.0,
                        "a fully opaque wash would hide text behind the pill again")
        self.assertIn("public var tintOpacity: Double", self.source)
        self.assertIn("public var increasedContrastTintOpacity: Double", self.source)
        self.assertIn("tintOpacity: Double = ConversationHeaderFade.defaultTintOpacity", self.source)
        self.assertIn(
            "increasedContrastTintOpacity: Double = ConversationHeaderFade.defaultIncreasedContrastTintOpacity",
            self.source)

    def _default_opacity(self, name: str) -> float:
        match = re.search(rf"public static let {name}: Double = ([0-9.]+)", self.source)
        self.assertIsNotNone(match, f"{name} is missing from the glass recipe")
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
    CURRENT_VERSION = "0.1.783"
    CURRENT_BUILD = "783"
    VERSION = "0.1.784"
    BUILD = "784"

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
            self.assertNotIn("releases/tag/v0.1.784", text,
                             f"{relative} links the unpublished app build as a release")


if __name__ == "__main__":
    unittest.main()
