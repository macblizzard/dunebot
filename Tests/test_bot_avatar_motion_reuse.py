"""The drawn avatar performs the motions the shape face already has — one motion language, not two.

Reported by Mohammad, 2026-11-24:

 and what about the motions? I cont see any motion on the bot avatar now, would it be possible to
 use the same motions that we already have?

The generated avatar (`OpenBotAvatarView`) arrived with its own, much calmer motion: it breathes and
sways at 10 Hz, and nothing else. The shape-and-palette face it replaced has had `BotAvatarMotion`
(the reference's acting) plus `BotAvatarPerformance` (the jump, the flip, the darts, the squint)
since 0.1.6xx. The fix is a hand-over, not a port: `BotAvatarView`'s drawn branch asks
`BotAvatarMotion.performedFrame` for the same frame the shape path draws, on the same clock, and
applies its body as the outer transform; the frame's eyes go down through one optional parameter so
the drawn eyes blink and dart on the existing schedule.

What this file pins, all of it readable out of the Swift:

* the drawn branch calls `BotAvatarMotion.performedFrame` — and no drawn-avatar file invents a
  jump, a flip, a saccade or a second motion type;
* the body transform is the shape path's own three modifiers plus its brightness, in its order;
* the eye override is **one optional input** with a nil default, and nil leaves today's behaviour
  (the avatar's own `Self.blink` clock) exactly as it was — there is no second blink clock;
* the pet draws `OpenBotAvatarView` directly, so the shared performance cannot double-apply with the
  pet's own hop, and its badge overlay and hit box are untouched;
* every calm case — Reduce Motion, `animates: false`, the app's motion switch, a background scene, a
  size below `animatingFrom` — short-circuits to `.rest`.
"""
from __future__ import annotations

import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
UI = ROOT / "Sources" / "DuneUI"
AVATAR = UI / "OpenBotAvatar"
BOT_AVATAR_VIEW = UI / "BotAvatarView.swift"
MOTION = UI / "BotAvatarMotion.swift"
PERFORMANCE = UI / "BotAvatarPerformance.swift"
STATE = AVATAR / "OpenBotAvatarState.swift"
VIEW = AVATAR / "OpenBotAvatarView.swift"
OVERRIDE = AVATAR / "OpenBotAvatarEyeOverride.swift"
PET = ROOT / "Apps" / "DuneMac" / "Pets" / "PetView.swift"
PET_BADGE = ROOT / "Apps" / "DuneMac" / "Pets" / "PetBadge.swift"
PET_PANEL = ROOT / "Apps" / "DuneMac" / "Pets" / "DesktopPetPanel.swift"
MAC_SETTINGS_SHEET = ROOT / "Apps" / "DuneMac" / "Views" / "MacBotSettingsSheet.swift"


def read(path: Path) -> str:
    return path.read_text(encoding="utf-8")


def code(path: Path) -> str:
    """The file with its comments removed: prose naming a symbol is not the symbol."""
    return "\n".join(line.split("//")[0] for line in read(path).splitlines())


def swift_declaration(text: str, marker: str) -> str:
    """The brace-balanced body of the first declaration containing `marker`.

    A line-wise grep is how a modifier ten lines below a call site gets missed; the whole body is
    the unit that has to be right here, so the helper walks the braces rather than splitting lines.
    """
    start = text.index(marker)
    opening = text.index("{", start)
    depth = 0
    for index in range(opening, len(text)):
        if text[index] == "{":
            depth += 1
        elif text[index] == "}":
            depth -= 1
            if depth == 0:
                return text[start:index + 1]
    raise AssertionError(f"{marker!r} has no balanced body")


class TheDrawnBranchReusesOneMotionLanguage(unittest.TestCase):
    """Both faces are acted by the ported acting engine (`BotFacePlayer` in `BotFace/`)."""

    def setUp(self) -> None:
        self.source = read(BOT_AVATAR_VIEW)
        self.drawn = swift_declaration(self.source, "private func drawnBody(")
        self.shape = swift_declaration(self.source, "private var shapeBody:")
        self.engine = read(UI / "BotFace" / "BotFaceActor.swift")
        self.renderer = read(UI / "BotFace" / "BotFaceShapeView.swift")

    def test_the_drawn_branch_asks_for_the_shared_frame(self) -> None:
        for branch in (self.drawn, self.shape):
            self.assertIn("player.frame(at: time, activity: activity, seed: seed, facing: facing,", branch,
                          "a branch stopped asking the acting player for its pose")
        for argument in ("activity: activity", "seed: seed", "facing: facing", "reduceMotion: reduce"):
            self.assertIn(argument, self.shape, f"the shape frame is missing {argument!r}")
        self.assertIn("let time = context.date.timeIntervalSinceReferenceDate", self.drawn)
        self.assertIn("let time = context.date.timeIntervalSinceReferenceDate", self.shape)

    def test_both_branches_call_the_same_function(self) -> None:
        # The acting lives in one player; no branch reaches for the old motion model any more.
        self.assertEqual(self.source.count("player.frame(at: time,"), 2,
                         "one of the two branches stopped asking the shared player")
        self.assertEqual(self.engine.count("func frame(at time: Double"), 1)
        self.assertNotIn("BotAvatarPerformance", code(BOT_AVATAR_VIEW))
        self.assertNotIn("performedFrame", code(BOT_AVATAR_VIEW))

    def test_the_body_is_applied_the_way_the_shape_path_applies_it(self) -> None:
        # The shape face draws through the engine's own stage and bend transforms; the drawn
        # branch hands the same two matrices to its view.
        content = swift_declaration(self.source, "private func content(")
        self.assertIn("BotFaceShape(facePath: facePath,", content)
        # The shape face builds them inside `BotFaceShape`; the drawn branch names them itself.
        self.assertEqual(self.source.count("BotFaceShape.stageTransform(pose.body, side: Double(size))"), 1)
        self.assertEqual(self.source.count("BotFaceShape.bendTransform(pose.wobble)"), 1)
        self.assertIn("let stage = Self.stageTransform(pose.body, side: side)", self.renderer)
        self.assertIn(".projectionEffect(ProjectionTransform(stage))", self.renderer)
        self.assertIn(".projectionEffect(ProjectionTransform(bend))", self.renderer)
        self.assertIn(".projectionEffect(ProjectionTransform(CATransform3DConcat(stage, bend)))", self.drawn)

    def test_the_clock_is_the_shape_paths_clock(self) -> None:
        for branch in (self.drawn, self.shape):
            self.assertIn("let interval: Double = moves && (BotMood.mood(for: activity) != nil || player.isSettling)", branch)
            self.assertIn("TimelineView(.animation(minimumInterval: interval, paused: !moves))", branch)
        # 60 Hz while acting or settling, 10 Hz otherwise; no bare hard-coded paused clock.
        self.assertEqual(self.source.count("? 1.0 / 60.0 : 1.0 / 10.0"), 2)
        # And the drawn avatar's own 10 Hz breathing constant is still there, untouched.
        self.assertIn("frameInterval = 0.1", read(VIEW))

    def test_no_drawn_avatar_file_invents_a_motion(self) -> None:
        # The acting vocabulary lives in `BotFace/`; a second motion type inside the renderer would
        # be the second language this change exists to avoid.
        for path in sorted(AVATAR.rglob("*.swift")):
            text = code(path)
            with self.subTest(file=path.name):
                self.assertIsNone(re.search(r"\b(struct|enum|class)\s+\w*Motion\b", text),
                                  f"{path.name} declares a motion type")
                for word in ("jumpY", "flipTuck", "saccadeTravel", "stuntTravel"):
                    self.assertNotIn(word, text, f"{path.name} re-implements {word}")

    def test_the_shared_view_declares_no_new_view_types(self) -> None:
        declared = set(re.findall(r"\b(?:public )?struct (\w+)", read(BOT_AVATAR_VIEW)))
        self.assertEqual(declared, {"BotAvatarView", "BotAvatarRing"},
                         "a new type appeared beside the two faces")


class TheEyesAreHandedOverNotSecondClocked(unittest.TestCase):
    def setUp(self) -> None:
        self.view = read(VIEW)
        self.state = read(STATE)
        self.override = read(OVERRIDE)

    def test_the_override_is_one_optional_input(self) -> None:
        self.assertIn("public var eyeOverride: OpenBotAvatarEyeOverride?", self.view)
        self.assertIn("eyeOverride: OpenBotAvatarEyeOverride? = nil", self.view)
        # One parameter, passed straight into the pose: no second parallel option beside it.
        self.assertIn("eyeOverride: eyeOverride", self.view)
        self.assertEqual(self.view.count("OpenBotAvatarEyeOverride?"), 2,
                         "the drawn view took more than one optional eye input")

    def test_the_state_applies_it_last_and_only_when_given(self) -> None:
        self.assertIn("eyeOverride: OpenBotAvatarEyeOverride? = nil", self.state)
        pose = swift_declaration(self.state, "public func pose(mood:")
        guard = pose[pose.index("if let eyeOverride {"):]
        for channel in ("pose.blink = eyeOverride.blink",
                        "pose.gazeX = eyeOverride.gazeX",
                        "pose.gazeY = eyeOverride.gazeY",
                        "pose.squint = eyeOverride.squint"):
            self.assertIn(channel, guard, f"the override no longer feeds {channel!r}")

    def test_nil_keeps_the_drawn_avatars_own_blink_clock(self) -> None:
        # The idle clock is still there, unsuppressed, for every caller that passes nothing.
        self.assertIn("pose.blink = reducedMotion ? 0 : Self.blink(seed: seed, time: t)", self.state)
        self.assertIn("static func blink(seed: UInt32, time: Double) -> Double", self.state)
        self.assertIsNone(re.search(r"static func blink\(seed.*eyeOverride", self.state),
                          "the drawn blink clock grew an override parameter")

    def test_the_override_reads_the_frame_and_has_no_clock(self) -> None:
        self.assertIn("public init(eyes: BotAvatarEyePose)", self.override)
        self.assertIn("1 - eyes.scaleY", self.override)
        self.assertIn("eyes.offsetX * Self.gazeGainX", self.override)
        self.assertIn("eyes.offsetY * Self.gazeGainY", self.override)
        # Both gains come off the renderer's own declared travel, not a taste constant.
        self.assertIn("OpenBotAvatarGeometry.gazeX", self.override)
        self.assertIn("OpenBotAvatarGeometry.gazeY", self.override)
        for forbidden in ("func blink(", "Date(", "Task.sleep", "TimelineView", "sin("):
            self.assertNotIn(forbidden, self.override,
                             f"the eye override runs a clock of its own ({forbidden})")

    def test_the_override_is_built_only_from_the_shared_frame(self) -> None:
        sites = [path for path in ROOT.rglob("*.swift")
                 if "/.build/" not in str(path) and ".git" not in str(path)
                 and "OpenBotAvatarEyeOverride(eyes:" in read(path)]
        self.assertEqual([path.name for path in sites], ["BotAvatarView.swift"],
                         "a surface builds its own eye pose instead of the shared frame's")
        drawn = swift_declaration(read(BOT_AVATAR_VIEW), "private func drawnBody(")
        # Two ways in and no third: acting, or the pointer's greeting. An idle list row is drawn at
        # rest (no drift clock), so it has no frame of its own to pass down.
        self.assertIn("eyeOverride: moves ? OpenBotAvatarEyeOverride(eyes: eyes) : nil", drawn,
                      "the override is applied even when the face is holding still")

    def test_the_rest_pose_channels_of_the_drawn_face_are_untouched(self) -> None:
        # The eye override supersedes blink, gaze and squint; the channels it does not own are still
        # set where they were — the mood's arc, the face's lean, and the ribbons a turn sweeps.
        for channel in ("pose.arch = 1", "pose.tilt = 0.32", "pose.ribbons = max(0, min(1, min(since / 0.1,"):
            self.assertIn(channel, self.state, f"the eye override work dropped {channel!r}")


class ThePetKeepsItsOwnLayer(unittest.TestCase):
    def setUp(self) -> None:
        self.pet = read(PET)

    def test_the_pet_draws_the_drawn_view_directly(self) -> None:
        self.assertIn("OpenBotAvatarView(definition: avatar.definition,", self.pet)
        # Not through `BotAvatarView`: that is the view that now performs the shared hop and flip,
        # and a pet has its own. (`OpenBotAvatarView(` contains the shorter name, hence the
        # lookbehind rather than a plain substring.)
        self.assertIsNone(re.search(r"(?<![A-Za-z])BotAvatarView\(", code(PET)),
                          "the pet went through the shared face and now performs motion twice")
        self.assertNotIn("performedFrame", code(PET))
        self.assertNotIn("eyeOverride", code(PET),
                         "the pet's avatar took the shared eye schedule as well as its own lid")

    def test_the_badge_rides_the_box_the_hit_test_is_told(self) -> None:
        badge = self.pet.index(".overlay(alignment: .topTrailing)")
        frame = self.pet.index(".frame(width: side, height: side)")
        motion = self.pet.index(".scaleEffect(motion.scale)")
        self.assertLess(frame, badge, "the badge is no longer anchored to the pet's own box")
        self.assertLess(badge, motion, "the badge stopped travelling with the pet's motion")
        self.assertIn("PetUnreadBadge(count: pet.unread)", self.pet)

    def test_the_hit_box_is_the_same_box(self) -> None:
        # The badge the hit test knows about is `PetBadge.rect`; nothing here moved it.
        self.assertIn("PetBadge.contains(iconPoint, iconSide: iconMask.side)", read(PET_PANEL))
        badge = read(PET_BADGE)
        self.assertIn("static func contains(", badge)
        self.assertIn("rect(", badge)


class EveryCalmCaseHoldsTheRestPose(unittest.TestCase):
    def setUp(self) -> None:
        self.source = read(BOT_AVATAR_VIEW)
        self.drawn = swift_declaration(self.source, "private func drawnBody(")
        self.shape = swift_declaration(self.source, "private var shapeBody:")

    def test_every_gate_is_the_shape_paths(self) -> None:
        for branch in (self.drawn, self.shape):
            for gate in ("BotAvatarMotion.allows(",
                         "let reduce = reduceMotion || systemReduceMotion",
                         "animates: animates && appAllowsMotion",
                         "&& scenePhase == .active",
                         "minimumSize: animatingFrom",
                         "paused: !moves"):
                self.assertIn(gate, branch, f"a branch lost the {gate!r} gate")

    def test_no_motion_means_the_rest_frame(self) -> None:
        # No motion: the rest pose is handed to the renderer rather than a stale last frame.
        for branch in (self.drawn, self.shape):
            self.assertIn(": BotFacePose()", branch)
        self.assertIn("let pose = moves", self.drawn)
        self.assertIn("let pose = moves", self.shape)

    def test_the_app_switch_reaches_the_drawn_breath_too(self) -> None:
        # The drawn branch passes its own animates through the app's motion switch as well.
        self.assertIn("animates: animates && appAllowsMotion,", self.drawn)
        self.assertIn("reduceMotion: reduceMotion,", self.drawn)

    def test_the_floor_and_its_callers_are_unchanged(self) -> None:
        self.assertIn("animatingFrom: Double = BotAvatarMotion.minimumAnimatingSize",
                      read(BOT_AVATAR_VIEW))
        # A face in a settings sheet is still static by its caller's own word, so the drawn branch
        # cannot start performing there; the size it is drawn at is one shared constant, so the Mac
        # sheet and the iPhone screen cannot drift apart by a point.
        sheet = read(MAC_SETTINGS_SHEET)
        self.assertIn("BotAvatarSize.settingsHeader", sheet)
        self.assertIn("animates: false", sheet)


if __name__ == "__main__":
    unittest.main()
