import CoreGraphics
import QuartzCore
import SwiftUI

/// Draws the acted face: the bot's body path under the engine's body transform and jelly bend, and
/// its two bar eyes under the engine's eye formulas — lids, wide, tilt, the 3D seat over the face,
/// the wobble, the micro-drift and the saccade lean.
///
/// The numbers follow the acting engine's renderer; only the seat is adapted (a flat body's eyes
/// ride a shallow dome rather than a cushion outline, since a Dunebot body is a flat path).
struct BotFaceShape: View {
    let facePath: Path
    let bodyColor: Color
    let eyeInk: Color
    let size: CGFloat
    let pose: BotFacePose
    let geometry: BotAvatarGeometry

    private static let degree = Double.pi / 180

    var body: some View {
        let side = Double(size)
        let scale = geometry.scale(forSide: side)
        let stage = Self.stageTransform(pose.body, side: side)
        let bend = Self.bendTransform(pose.wobble)
        let bars = geometry.eyes.bars
        let sepHalf = Double(bars.count == 2 ? (bars[1].x + bars[1].width / 2) - (bars[0].x + bars[0].width / 2) : 0) / 2
        ZStack(alignment: .topLeading) {
            facePath.fill(bodyColor)
                .projectionEffect(ProjectionTransform(bend))
            ForEach(Array(bars.enumerated()), id: \.offset) { index, bar in
                let cx = bar.x + bar.width / 2
                let cy = bar.y + bar.height / 2
                let rest = geometry.point(BotAvatarPoint(x: cx, y: cy), inSide: side)
                let sideSign: Double = index == 0 ? -1 : 1
                let shut: Double = pose.isStill
                    ? min(max(pose.eyes.lids, 0), 1)
                    : (index == 0 ? pose.lidsLeft : pose.lidsRight)
                let eye = Self.eyeShape(rest: CGPoint(x: rest.x, y: rest.y),
                                        sideSign: sideSign, shut: shut, pose: pose,
                                        side: side, sepHalf: sepHalf,
                                        eyeW: geometry.eyes.width * scale,
                                        eyeH: geometry.eyes.height * scale)
                Capsule()
                    .fill(eyeInk)
                    .frame(width: eye.w, height: eye.h)
                    .rotationEffect(.degrees(eye.angle / Self.degree))
                    .opacity(eye.opacity)
                    .offset(x: eye.x - eye.w / 2, y: eye.y - eye.h / 2)
            }
        }
        .frame(width: size, height: size, alignment: .topLeading)
        .projectionEffect(ProjectionTransform(stage))
    }

    // MARK: - Eye

    struct EyeLayout {
        var x: Double, y: Double, w: Double, h: Double
        /// Radians.
        var angle: Double
        var opacity: Double
    }

    static func eyeShape(rest: CGPoint, sideSign: Double, shut: Double, pose: BotFacePose,
                         side: Double, sepHalf: Double, eyeW: Double, eyeH: Double) -> EyeLayout {
        let body = pose.body
        let eyes = pose.eyes
        func beyond(_ v: Double) -> Double {
            abs(v) <= 1 ? v : (v < 0 ? -1 : 1) * (1 + 0.35 * tanh((abs(v) - 1) / 0.35))
        }
        let glance = 1.0
        let totalTurn = body.turn + beyond(eyes.x) * FaceEyes.across * glance
        let totalTip = body.tip + beyond(eyes.y) * FaceEyes.down * glance
        let seat = self.seat(x: Double(rest.x), y: Double(rest.y), side: side,
                             turn: totalTurn, tip: totalTip)

        // Jelly wobble about the face's foot (bottom centre), as the engine places it.
        let wobble = pose.isStill ? FaceJelly.rest : pose.wobble
        let footX = side / 2, footY = side
        let dx = Double(rest.x) - footX, dy = Double(rest.y) - footY
        let wx = wobble.squash * dx - wobble.lean * dy
        let wy = -wobble.squash * dy

        // Subtle stereo gaze convergence: draw ~5 % closer when leaning in closely.
        let focus = min(max(body.tip / 20, -0.5), 1.0)
        let convergeX = -sideSign * sepHalf * 0.055 * focus

        // Living loop-locked micro-drift & eye-breath (exact 0/cos(0) at phase 0 and 1).
        let once = pose.once || pose.isStill
        let period = max(pose.period, 1e-6)
        let driftK1 = once ? 0.0 : max(1, (period / 2.9).rounded())
        let driftK2 = once ? 0.0 : max(1, (period / 4.7).rounded())
        let breathK = once ? 0.0 : max(1, (period / 3.4).rounded())
        let phase = pose.isStill ? 0 : pose.phase
        let driftX = once ? 0 : side * 0.005 * sin(2 * Double.pi * driftK1 * phase + 0.35 * sideSign)
        let driftY = once ? 0 : side * 0.004 * cos(2 * Double.pi * driftK2 * phase)
        let eyeBreath = once ? 0 : 0.025 * sin(2 * Double.pi * breathK * phase)

        let wideBoost = min(max(eyes.wide, 0), 1) * 0.16
        let asym = min(max(eyes.tilt, -1), 1) * 0.075 * sideSign

        let depthScale = seat.scale
        let baseW = eyeW * min(max(seat.wide * depthScale, 0.12), 1.25)
        let baseH = eyeH * min(max(seat.high * depthScale, 0.2), 1.25)
        let w = max(eyeW * 0.22, baseW * (1 + 0.16 * shut - 0.04 * wideBoost))
        let openFactor = max(0.0, (1 + wideBoost + asym + eyeBreath) * (1 - 0.90 * shut))
        let h = max(eyeW * 0.42, baseH * openFactor)

        // Top-down weighted eyelid closure: upper lid drops ~72 %, lower lifts ~28 %.
        let lidDropY = (baseH - h) * 0.22 * shut - wideBoost * baseH * 0.06

        let x = Double(rest.x) + seat.dx + wx + convergeX + driftX
        let y = Double(rest.y) + seat.dy + wy + lidDropY + driftY

        // Organic micro-tilt: smoothly soft-clamped ±7.5°.
        let saccadeTilt = tanh(pose.gazeSpeed * 0.11) * 0.08
        let domeTilt = 0.045 * softUnit(eyes.x) * softUnit(eyes.y)
        let curiousTilt = 0.04 * min(max(eyes.tilt, -1), 1)
        let angle = 0.13 * tanh((saccadeTilt + domeTilt + curiousTilt) / 0.13)

        let k = min(max((seat.facing - 0.05) / 0.25, 0), 1)
        let opacity = k * k * (3 - 2 * k)
        return EyeLayout(x: x, y: y, w: w, h: h, angle: angle, opacity: opacity)
    }

    /// Where a point on the face shows as the body turns and tips: a shallow dome's perspective, the
    /// flat-body counterpart of the engine's solid seat.
    static func seat(x: Double, y: Double, side: Double, turn: Double, tip: Double)
        -> (dx: Double, dy: Double, wide: Double, high: Double, facing: Double, scale: Double) {
        let qx = x - side / 2, qy = y - side / 2
        let radius = side * 0.46, depth = side * 0.28
        let share = min(hypot(qx, qy) / max(radius, 1e-6), 0.95)
        let z0 = depth * sqrt(max(0, 1 - share * share))
        let tipC = cos(tip * degree), tipS = sin(tip * degree)
        let turnC = cos(turn * degree), turnS = sin(turn * degree)
        let y1 = qy * tipC + z0 * tipS
        let z1 = -qy * tipS + z0 * tipC
        let x2 = qx * turnC + z1 * turnS
        let z2 = -qx * turnS + z1 * turnC
        func shown(_ px: Double, _ py: Double, _ pz: Double) -> (Double, Double) {
            let near = 1 / max(0.2, 1 - pz / (side * 2.5))
            return (px * near, py * near)
        }
        let now = shown(x2, y1, z2), then = shown(qx, qy, z0)
        let facing = max(0, cos(turn * degree) * cos(tip * degree))
        let nearNow = 1 / max(0.2, 1 - z2 / (side * 2.5))
        let nearThen = 1 / max(0.2, 1 - z0 / (side * 2.5))
        let depthScale = min(max(nearNow / nearThen, 0.78), 1.18)
        let shrink = 0.58 + 0.42 * facing
        return (now.0 - then.0, now.1 - then.1, shrink, shrink, facing, depthScale)
    }

    static func softUnit(_ v: Double) -> Double {
        let a = abs(v)
        guard a > 0.85 else { return v }
        return (v < 0 ? -1 : 1) * (0.85 + 0.15 * tanh((a - 0.85) / 0.15))
    }

    // MARK: - Transforms

    /// The body's transform: squashed, tipped, turned and rolled about its middle with the engine's
    /// perspective depth, then moved by x/y shares of its side.
    static func stageTransform(_ body: FaceBody, side: Double) -> CATransform3D {
        let squash = body.squash * 1.4
        var depth = CATransform3DIdentity
        depth.m34 = -1.0 / (side * 2.5)
        var t = CATransform3DMakeScale(1 + squash, 1 - squash, 1)
        t = CATransform3DConcat(t, CATransform3DMakeRotation(-body.tip * degree, 1, 0, 0))
        t = CATransform3DConcat(t, CATransform3DMakeRotation(body.turn * degree, 0, 1, 0))
        t = CATransform3DConcat(t, CATransform3DMakeRotation(body.roll * degree, 0, 0, 1))
        t = CATransform3DConcat(t, depth)
        t = CATransform3DConcat(t, CATransform3DMakeTranslation(body.x * side, body.y * side, 0))
        return t
    }

    /// The jelly wobble: wider and shorter by `squash`, the top running sideways by `lean`.
    static func bendTransform(_ wobble: FaceJelly) -> CATransform3D {
        var t = CATransform3DMakeScale(1 + wobble.squash, 1 - wobble.squash, 1)
        t.m21 = -wobble.lean
        return t
    }
}
