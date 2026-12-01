"""The mark's eyes blink on the boot screen — and nothing else on it moves.

The brand's mark is a dune with two ember eyes, and those eyes double as the status light. On the
launch screen there is no bot and no state yet, so the one thing the eyes may say there is "alive":
they close and reopen, they never change colour, they never leave their sockets, and nothing else on
the mark animates.

The blink is a pair of lids, not a fade of the picture. Each eye already has a night socket in the
brand's artwork; the lid is that socket's own colour coming down over the drawn ember — the same
construction the brand's `master-square.svg` uses (`#0B1020` ellipse, ember ellipse inside it).

These are source guards: the SwiftUI typechecks on CI, not here. `Tests/test_boot_surface.py` stays
the pixel guard for the artwork itself — this file must not add an asset, and does not.
"""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

BOOT = ROOT / "Sources/DuneUI/BootScreen.swift"
TOKENS = ROOT / "Sources/DuneUI/Tokens.swift"
GATE = ROOT / "Sources/DuneAppKit/LaunchGateView.swift"
MOBILE_APP = ROOT / "Apps/DuneMobile/DuneMobileApp.swift"
MAC_APP = ROOT / "Apps/DuneMac/DuneMacApp.swift"
FIRST_RUN = ROOT / "Apps/DuneMac/Conversation/ConversationPane.swift"

BRAND = ROOT / "docs" / "brand"
BRAND_MD = BRAND / "brand.md"
BRAND_TOKENS = BRAND / "tokens.json"
LOCKUP_SVG = BRAND / "lockup-horizontal.svg"
SPLASH_SVG = BRAND / "splash-1290x2796.svg"

WEB = ROOT / "duned" / "assets" / "web"
WEB_MARK = WEB / "mark.svg"
WEB_MARK_BLINK = WEB / "mark-blink.svg"
WEB_ASSETS_RS = ROOT / "duned" / "src" / "web" / "assets.rs"
WEB_MOD_RS = ROOT / "duned" / "src" / "web" / "mod.rs"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


SOURCE = read(BOOT)


def constant(name: str, text: str = SOURCE) -> float:
    """The number in `static let <name>: Double = <number>` (or `: CGFloat`)."""
    match = re.search(rf"{name}: (?:Double|CGFloat) = ([0-9.]+)", text)
    if match is None:
        raise AssertionError(f"{name} is not a Double or CGFloat constant in BootScreen.swift")
    return float(match.group(1))


def closed_range(name: str, text: str = SOURCE) -> tuple[float, float]:
    """The bounds of `static let <name>: ClosedRange<Double> = <lo> ... <hi>`."""
    match = re.search(rf"{name}: ClosedRange<Double> = ([0-9.]+) \.\.\. ([0-9.]+)", text)
    if match is None:
        raise AssertionError(f"{name} is not a ClosedRange<Double> in BootScreen.swift")
    return float(match.group(1)), float(match.group(2))


class TheEyesBlink(unittest.TestCase):
    """A blink closes and reopens, then rests — and the rest is not a metronome."""

    def test_one_blink_is_a_hundred_to_a_hundred_and_sixty_milliseconds(self) -> None:
        close = constant("lidCloseDuration")
        open_ = constant("lidOpenDuration")
        self.assertGreater(close, 0.0)
        self.assertGreater(open_, 0.0)
        self.assertGreaterEqual(close + open_, 0.100,
                                "a blink this fast is a flicker, not an eyelid")
        self.assertLessEqual(close + open_, 0.160,
                             "a blink this slow reads as a wink")
        self.assertGreaterEqual(close, open_ * 0.7,
                                "a real lid closes about as fast as it opens")

    def test_the_double_blink_is_a_blink_too(self) -> None:
        close = constant("doubleBlinkCloseDuration")
        open_ = constant("doubleBlinkOpenDuration")
        self.assertGreaterEqual(close + open_, 0.100)
        self.assertLessEqual(close + open_, 0.160)
        gap_lo, gap_hi = closed_range("doubleBlinkGap")
        self.assertGreater(gap_lo, 0.0)
        self.assertLess(gap_lo, gap_hi)
        self.assertLess(gap_hi, 0.6, "a double is two blinks, not two blinks and a rest")

    def test_the_rest_between_blinks_is_long_and_never_the_same(self) -> None:
        lo, hi = closed_range("blinkInterval")
        self.assertGreaterEqual(lo, 2.5, "blinking faster than this reads as a nervous tic")
        self.assertLessEqual(hi, 9.0)
        self.assertGreater(hi - lo, 1.5, "a fixed interval is a metronome")
        self.assertIn("Double.random(in: BootScreen.blinkInterval)", SOURCE,
                      "the pause is drawn from the range on every pass")

    def test_it_starts_early_enough_to_be_seen(self) -> None:
        delay = constant("firstBlinkDelay")
        self.assertGreater(delay, 0.2, "a blink on the first frame reads as a broken picture")
        self.assertLessEqual(delay, 1.2, "a launch that is over in a second should still show one")

    def test_a_double_happens_sometimes(self) -> None:
        chance = constant("doubleBlinkChance")
        self.assertGreater(chance, 0.0)
        self.assertLess(chance, 0.5, "a double every other blink is a twitch")
        self.assertIn("Double.random(in: 0 ... 1) < BootScreen.doubleBlinkChance", SOURCE)

    def test_the_loop_runs_while_the_screen_shows_and_stops_after(self) -> None:
        # The gate fades the splash rather than removing it, so the loop is keyed on whether the
        # launch surface is still on show — an invisible screen must not blink for the life of the
        # app.
        self.assertIn("guard showing, !reduceMotion else {", SOURCE)
        self.assertIn(".task(id: BlinkKey(showing: isShowing, reduceMotion: reduceMotion))", SOURCE)
        self.assertIn(".environment(\\.bootScreenIsShowing, readiness.showsBootScreen)", read(GATE))


class TheBlinkIsALidNotAFade(unittest.TestCase):
    """The eyes close into their sockets. They do not dim, and the picture does not move."""

    def test_the_eyes_are_drawn_from_the_tokens(self) -> None:
        self.assertIn("Tokens.ember", SOURCE,
                      "the drawn eye is the brand's ember token, not a literal colour")
        self.assertIn("Tokens.bootSurface", SOURCE,
                      "the lid is the socket's own night, so a closed eye is the artwork's socket")

    def test_no_colour_is_written_literal_in_the_boot_screen(self) -> None:
        for literal in re.findall(r"(?:Color\(hex:|Hex\(|#[0-9A-Fa-f]{6}|Color\(red:)", SOURCE):
            self.fail(f"BootScreen.swift writes a colour literal ({literal}); tokens live in Tokens.swift")

    def test_the_lid_comes_down_from_the_top(self) -> None:
        self.assertIn(".mask(alignment: .top)", SOURCE,
                      "an eyelid descends; a lid that grew from the middle would be a pupil")

    def test_both_eyes_blink(self) -> None:
        # One `lid` for the pair: a mark that winks has said something, and this screen has nothing
        # to say.
        self.assertEqual(SOURCE.count("lid: lid"), 2, "both marks take the one lid value")
        self.assertEqual(SOURCE.count("@State private var lid"), 1)
        for name in ("lockupEyes", "splashEyes"):
            block = SOURCE.split(f"static let {name}: [Eye] = [", 1)[1].split("]", 1)[0]
            self.assertEqual(block.count("Eye(centre:"), 2, f"{name} must be a pair")

    def test_the_eyes_sit_where_the_artwork_has_them(self) -> None:
        """The overlay is placed from the artwork's own geometry, not by eye.

        The masters under `docs/brand/` are the source: `lockup-horizontal.svg` and
        `splash-1290x2796.svg` place the mark with a `translate` and a `scale`, and the ember is the
        ellipse with radii 33 x 38 in the mark's own 1024 space. The Swift fractions must be those
        numbers — a typo in a fraction is an eye drawn on the sand.
        """
        for svg, artwork, name in ((LOCKUP_SVG, (1600, 460), "lockupEyes"),
                                   (SPLASH_SVG, (1290, 2796), "splashEyes")):
            with self.subTest(artwork=svg.name):
                text = read(svg)
                match = re.search(
                    r'transform="translate\(([-0-9.]+) ([-0-9.]+)\) scale\(([0-9.]+)\)"', text)
                if match is None:
                    self.fail(f"{svg.name} no longer places the mark with a transform")
                tx, ty, scale = (float(value) for value in match.groups())
                ellipses = [(float(cx), float(cy), float(rx), float(ry))
                            for cx, cy, rx, ry in re.findall(
                                r'<ellipse cx="([0-9.]+)" cy="([0-9.]+)" rx="([0-9.]+)" ry="([0-9.]+)"',
                                text)]
                # The ember, not the night socket drawn around it: radii 33 x 38 in the mark's own
                # 1024 space (the socket is 39 x 44).
                ellipses = [ellipse for ellipse in ellipses if (ellipse[2], ellipse[3]) == (33.0, 38.0)]
                self.assertEqual(len(ellipses), 2,
                                 f"{svg.name} should hold the mark's two ember ellipses")
                expected = [((tx + scale * cx) / artwork[0], (ty + scale * cy) / artwork[1],
                             (scale * rx) / artwork[0], (scale * ry) / artwork[1])
                            for cx, cy, rx, ry in ellipses]
                block = SOURCE.split(f"static let {name}: [Eye] = [", 1)[1].split("]", 1)[0]
                written = [(float(x) / float(sx), float(y) / float(sy),
                            float(rx) / float(srx), float(ry) / float(sry))
                           for x, sx, y, sy, rx, srx, ry, sry in re.findall(
                               r"Eye\(centre: CGPoint\(x: ([0-9.]+) / ([0-9.]+), "
                               r"y: ([0-9.]+) / ([0-9.]+)\),\s*"
                               r"radii: CGSize\(width: ([0-9.]+) / ([0-9.]+), "
                               r"height: ([0-9.]+) / ([0-9.]+)\)\)",
                               block, re.S)]
                self.assertEqual(len(written), 2, f"BootScreen.{name} must be two eyes")
                for index, (want, got) in enumerate(zip(expected, written)):
                    for label, a, b in zip(("x", "y", "rx", "ry"), want, got):
                        self.assertAlmostEqual(
                            a, b, places=5,
                            msg=f"{name}[{index}].{label} is {b:.6f}, the artwork says {a:.6f}")

    def test_the_drawn_eye_stays_inside_its_socket(self) -> None:
        # The artwork draws the ember at 33 x 38 inside a 39 x 44 night socket. The overlay has to
        # cover the baked ember without spilling onto the sand: 39/33 is the ceiling.
        inset = constant("eyeInset")
        self.assertGreater(inset, 1.0, "the overlay must cover the baked ember")
        self.assertLessEqual(inset, 39.0 / 33.0, "beyond the socket the eye would paint on the sand")

    def test_the_blink_says_nothing(self) -> None:
        # No state, no colour change: the ember is the status light everywhere a bot is drawn, and
        # this screen must not borrow that grammar.
        for forbidden in ("BotState", "BotStateBadge", "activity:", "thinking", "blocked"):
            self.assertNotIn(forbidden, SOURCE,
                             f"the blink means nothing beyond being alive — found {forbidden}")


class ReduceMotionStopsIt(unittest.TestCase):
    """Reduce Motion stops the blink; it does not shorten it."""

    def test_the_branch_exists_and_reads_the_system_setting(self) -> None:
        self.assertIn("@Environment(\\.accessibilityReduceMotion) private var reduceMotion", SOURCE)
        self.assertIn("!reduceMotion", SOURCE)

    def test_the_reduced_branch_leaves_the_eyes_open(self) -> None:
        branch = SOURCE.split("guard showing, !reduceMotion else {", 1)[1].split("}", 1)[0]
        self.assertIn("lid = 0", branch,
                      "with Reduce Motion the eyes are open at rest and stay there")

    def test_it_is_stopped_rather_than_slowed(self) -> None:
        # `docs/brand/brand.md`: "Reduce Motion stops motion rather than shortening it." A second,
        # slower set of durations would be the other choice, and it is not this one.
        for forbidden in ("slowLidClose", "reducedBlinkInterval", "reduceMotion ?"):
            self.assertNotIn(forbidden, SOURCE,
                             "Reduce Motion turns the blink off; it does not retime it")


class BothAppsGetItFromTheOneView(unittest.TestCase):
    """The blink lives in `DuneUI`'s boot screen, which is the picture in both shells."""

    def test_the_phone_and_the_mac_both_draw_the_shared_boot_screen(self) -> None:
        for path in (MOBILE_APP, MAC_APP):
            self.assertIn("BootScreen()", read(path), f"{path.name} must draw the shared boot screen")

    def test_neither_shell_draws_eyes_of_its_own(self) -> None:
        for path in sorted((ROOT / "Apps").rglob("*.swift")):
            self.assertNotIn("Tokens.ember", read(path),
                             f"{path.relative_to(ROOT)} draws an ember of its own; the eyes belong "
                             f"to DuneUI's BootScreen")

    def test_the_mac_first_run_pane_does_not_blink(self) -> None:
        # It draws the same lockup, but it is app chrome with a sign-in door on it — not the launch
        # surface, and it must not blink.
        source = read(FIRST_RUN)
        self.assertIn('Image("DunebotLockup")', source)
        for forbidden in ("BootScreen", "BootEyes", "accessibilityReduceMotion", "withAnimation("):
            self.assertNotIn(forbidden, source,
                             f"the first-run pane stays still; it drew {forbidden}")


class TheWebFirstPaintBlinksToo(unittest.TestCase):
    """The web app's first paint is its sign-in card, and the mark on it blinks — in the asset."""

    def test_the_sign_in_card_uses_the_blinking_mark(self) -> None:
        source = read(WEB_MOD_RS)
        login = source.split("fn login_form(", 1)[1].split("\n}", 1)[0]
        self.assertIn('src="/app/assets/mark-blink.svg"', login,
                      "the first paint draws the blinking mark")
        # The favicon and the rail keep the still one: a tab icon that blinks never settles.
        self.assertIn('href="/app/assets/mark.svg"', source)
        # The rail's mark is the sidebar header's own size (`Geometry.sidebarHeaderButton`, 28 pt),
        # not a number of its own: the shell is the Mac's shell (Phases 1–2 of `WEB_PARITY.md`).
        self.assertIn('src="/app/assets/mark.svg" alt="" width="28" height="28"', source)

    def test_the_asset_is_served(self) -> None:
        source = read(WEB_ASSETS_RS)
        self.assertIn('pub const MARK_BLINK: &str = include_str!("../../assets/web/mark-blink.svg");',
                      source)
        self.assertIn('"mark-blink.svg" => Some((MARK_BLINK, "image/svg+xml"))', source)

    def test_the_asset_animates_the_eyes_and_respects_reduce_motion(self) -> None:
        svg = read(WEB_MARK_BLINK)
        self.assertIn("@keyframes blink", svg)
        self.assertRegex(svg, r"animation:\s*blink\s+([0-9.]+)s")
        self.assertIn("scaleY", svg, "the eye closes; it does not fade out")
        self.assertEqual(svg.count('class="eye"'), 2, "both eyes, and only the ember ellipses")
        reduced = svg.split("prefers-reduced-motion", 1)[1]
        self.assertIn("animation: none", reduced.split("}", 1)[0],
                      "Reduce Motion leaves the eyes open")

    def test_the_blinking_asset_invents_no_colour_or_background(self) -> None:
        svg = read(WEB_MARK_BLINK)
        still = read(WEB_MARK)
        for colour in set(re.findall(r"#[0-9A-Fa-f]{6}", svg)):
            self.assertIn(colour, still,
                          f"{colour} is not in mark.svg: the blink is the still mark plus a lid")
        # And its field is the boot surface, exactly as the still mark's is.
        for fill in re.findall(r'<rect[^>]*fill="(#[0-9A-Fa-f]{6})"', svg):
            self.assertEqual(fill.upper(), "#0B1020")


class TheTokensAndTheDocsAgree(unittest.TestCase):
    def test_the_swift_ember_is_the_brand_ember(self) -> None:
        brand = json.loads(read(BRAND_TOKENS))["color"]["ember"].lstrip("#").upper()
        match = re.search(r"ember = Color\(hex: 0x([0-9A-Fa-f]{6})\)", read(TOKENS))
        if match is None:
            self.fail("Tokens.ember is the Swift name of the brand's ember")
        self.assertEqual(match.group(1).upper(), brand,
                         "the boot screen's eyes and docs/brand/tokens.json must not drift")

    def test_the_brand_guide_says_what_the_blink_means(self) -> None:
        doc = read(BRAND_MD)
        motion = doc.split("## Motion", 1)[1].split("## ", 1)[0]
        self.assertRegex(motion, r"(?i)eyes blink")
        self.assertRegex(motion, r"(?i)eyes are the only moving element")
        self.assertRegex(motion, r"(?i)blink means nothing")
        self.assertRegex(motion, r"(?i)reduce motion")


if __name__ == "__main__":
    unittest.main()
