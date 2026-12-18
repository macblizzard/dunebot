import CoreGraphics
import Foundation
import DuneKit

// MARK: - The track for one (mood, bot)

/// One mood's full acting track for one bot: the spring-smoothed samples, the jelly wobble that
/// follows them, and the eye bookkeeping the renderer needs (blink smoothing per eye, gaze speed).
/// Built once per (mood, seed, facing) and cached — the samples are a pure function of those.
final class BotFaceTrack {
    let mood: BotMood
    let period: Double
    let once: Bool
    let samples: [(at: Double, body: FaceBody, eyes: FaceEyes)]
    let wobble: [FaceJelly]
    let gazeVelX: [Double]
    let lidsLeft: [Double]
    let lidsRight: [Double]

    init(mood: BotMood, facing: Int, seed: Int) {
        let loop = FaceLoop(mood, facing: facing, seed: seed)
        let samples = loop.softSamples(once: mood.once)
        let wobble = FaceJelly.follow(samples, period: loop.period, once: mood.once)
        let count = samples.count
        let unique = mood.once ? count : max(1, count - 1)
        let period = loop.period

        // Gaze speed along x, wrapped across the loop seam — the renderer leans the eyes by it.
        var velocity = [Double](repeating: 0, count: count)
        for i in 0..<count {
            if !mood.once && i == count - 1 { continue }
            let prev = mood.once ? max(0, i - 1) : (i - 1 + unique) % unique
            let next = mood.once ? min(count - 1, i + 1) : (i + 1) % unique
            var dt = samples[next].at - samples[prev].at
            if !mood.once && dt <= 0 { dt += period }
            dt = max(dt, 1.0 / 60.0)
            let dTurn = FaceBody.shortestAngleDelta(from: samples[prev].body.turn, to: samples[next].body.turn)
            let dx = (samples[next].eyes.x - samples[prev].eyes.x) + dTurn / FaceEyes.across
            velocity[i] = dx / dt
        }
        if !mood.once && count > 1 { velocity[count - 1] = velocity[0] }

        self.mood = mood
        self.period = period
        self.once = mood.once
        self.samples = samples
        self.wobble = wobble
        self.gazeVelX = velocity
        self.lidsLeft = Self.smoothedLids(samples, lag: 0, once: mood.once, unique: unique)
        self.lidsRight = Self.smoothedLids(samples, lag: 1, once: mood.once, unique: unique)
    }

    private static func smoothedLids(_ samples: [(at: Double, body: FaceBody, eyes: FaceEyes)],
                                     lag: Int, once: Bool, unique: Int) -> [Double] {
        let count = samples.count
        guard count > 0 else { return [] }
        func lid(_ index: Int) -> Double {
            let shifted = index - lag
            let j = once ? min(max(shifted, 0), count - 1) : ((shifted % unique) + unique) % unique
            return min(max(samples[j].eyes.lids, 0), 1)
        }
        var out = [Double](repeating: 0, count: count)
        for i in 0..<count {
            out[i] = 0.12 * lid(i - 2) + 0.22 * lid(i - 1) + 0.32 * lid(i) + 0.22 * lid(i + 1) + 0.12 * lid(i + 2)
        }
        if !once && count > 1 { out[count - 1] = out[0] }
        return out
    }
}

// MARK: - The player

/// What one tick of the face renders: the pose the engine's routines put it in, plus the small
/// derived channels the eyes are drawn from.
struct BotFacePose: Equatable, Sendable {
    static let rest = BotFacePose()
    var body: FaceBody = .rest
    var eyes: FaceEyes = .rest
    var wobble: FaceJelly = .rest
    /// 0…1 through the current routine (0 when resting).
    var phase: Double = 0
    var period: Double = 0
    var once: Bool = false
    var gazeSpeed: Double = 0
    var lidsLeft: Double = 0
    var lidsRight: Double = 0
    /// Whether the face is mid-act (or easing back from one) and should keep ticking.
    var isActing: Bool = false
    /// Reduce Motion: a single still expression for the mood, held.
    var isStill: Bool = false
}

/// Plays the face routines for a bot: mood in, pose out, with the same C² quintic blends, settle
/// back to rest and jelly wobble the acting engine uses. Pure of any view: a view asks it for a pose
/// at a wall-clock instant and draws it.
final class BotFacePlayer {
    /// Blend into a new routine's start pose: 0.32 s normally, 0.22 s into a once-only routine.
    static let bridgeLength = 0.32
    static let onceBridgeLength = 0.22
    /// Ease back to rest when the act ends (or the mood goes).
    static let settleLength = 0.32
    /// Ease into a once-only routine when nothing was playing (eyes only in the engine; the body
    /// starts from rest anyway).
    static let onceEntryLength = 0.18

    private var mood: BotMood?
    private var since: Double = 0
    private var track: BotFaceTrack?
    private var bridge: (from: BotFacePose, begin: Double, duration: Double)?
    private var settle: (from: BotFacePose, begin: Double, duration: Double)?
    private var moving = false

    init() {}

    /// True while the face is still easing back to rest after its act ended.
    var isSettling: Bool { settle != nil && moving }

    /// Cached tracks per (mood, facing, seed).
    private static var tracks: [String: BotFaceTrack] = [:]
    private static let lock = NSLock()

    private static func track(for mood: BotMood, facing: Int, seed: Int) -> BotFaceTrack {
        let key = "\(mood.rawValue)|\(facing)|\(seed)"
        lock.lock(); defer { lock.unlock() }
        if let existing = tracks[key] { return existing }
        let made = BotFaceTrack(mood: mood, facing: facing, seed: seed)
        tracks[key] = made
        return made
    }

    /// One tick: `time` is wall-clock seconds (any monotonic clock), `activity` what the bot is
    /// doing. Returns the pose to draw now. Call once per TimelineView tick, in order.
    func frame(at time: Double, activity: BotAvatarActivity, seed: Int, facing: Int,
                      reduceMotion: Bool = false) -> BotFacePose {
        let wanted = BotMood.mood(for: activity)

        if reduceMotion {
            // A still expression for the mood, held; nothing moves.
            if mood != wanted { mood = wanted; since = time; track = wanted.map { Self.track(for: $0, facing: facing, seed: seed) }; bridge = nil; settle = nil }
            var still = BotFacePose()
            still.isStill = true
            if let wanted {
                still.eyes = FaceRoutines.still(wanted, facing: facing)
            }
            return still
        }

        if wanted != mood {
            let current = evaluate(time)
            let wasActive = moving
            if let next = wanted {
                track = Self.track(for: next, facing: facing, seed: seed)
                mood = next
                since = time
                settle = nil
                let duration = next.once
                    ? (wasActive ? Self.onceBridgeLength : Self.onceEntryLength)
                    : Self.bridgeLength
                bridge = (from: current, begin: time, duration: duration)
            } else {
                mood = nil
                track = nil
                since = time
                bridge = nil
                settle = (from: current, begin: time, duration: Self.settleLength)
            }
        }
        return evaluate(time)
    }

    /// The pose `time` seconds on, from the current mood, bridge and settle state.
    private func evaluate(_ time: Double) -> BotFacePose {
        // Easing back to rest after the act ended.
        if let settle {
            let u = (time - settle.begin) / max(settle.duration, 1e-6)
            if u >= 1 {
                self.settle = nil
                moving = false
                return BotFacePose()
            }
            let k = FaceBody.quintic(min(max(u, 0), 1))
            moving = true
            return Self.mix(settle.from, .rest, k, acting: true)
        }
        guard let mood, let track else {
            moving = false
            return BotFacePose()
        }
        let elapsed = time - since
        var local = elapsed
        if mood.once {
            local = min(max(elapsed, 0), track.period)
        } else {
            local = local.truncatingRemainder(dividingBy: track.period)
            if local < 0 { local += track.period }
        }
        var target = Self.sample(track, at: local, once: mood.once)
        if let bridge {
            let u = (time - bridge.begin) / max(bridge.duration, 1e-6)
            if u < 1 {
                let k = FaceBody.quintic(min(max(u, 0), 1))
                target = Self.mix(bridge.from, target, k, acting: true)
            } else {
                self.bridge = nil
            }
        }
        if mood.once && elapsed >= track.period {
            // The routine has finished: back to rest (its own last pose is already rest).
            moving = false
            return BotFacePose()
        }
        target.period = track.period
        target.once = track.once
        target.phase = local / max(track.period, 1e-6)
        target.isActing = true
        moving = true
        return target
    }

    private static func sample(_ track: BotFaceTrack, at local: Double, once: Bool) -> BotFacePose {
        let samples = track.samples
        let count = samples.count
        guard count > 0 else { return BotFacePose() }
        var pose = BotFacePose()
        guard count > 1, track.period > 0 else {
            pose.body = samples[0].body
            pose.eyes = samples[0].eyes
            pose.wobble = track.wobble.first ?? .rest
            pose.gazeSpeed = track.gazeVelX.first ?? 0
            pose.lidsLeft = track.lidsLeft.first ?? 0
            pose.lidsRight = track.lidsRight.first ?? 0
            return pose
        }
        var u = local
        if u <= samples[0].at { u = samples[0].at }
        let last = count - 1
        if u >= samples[last].at {
            pose.body = samples[last].body
            pose.eyes = samples[last].eyes
            pose.wobble = track.wobble[last]
            pose.gazeSpeed = track.gazeVelX[last]
            pose.lidsLeft = track.lidsLeft[last]
            pose.lidsRight = track.lidsRight[last]
            return pose
        }
        var low = 0, high = last
        while low + 1 < high {
            let mid = (low + high) >> 1
            if samples[mid].at <= u { low = mid } else { high = mid }
        }
        let a = samples[low], b = samples[high]
        let span = b.at - a.at
        let k = span > 1e-12 ? (u - a.at) / span : 0
        pose.body = a.body.mixed(b.body, k)
        pose.eyes = a.eyes.mixed(b.eyes, k)
        if track.wobble.count == count {
            let wa = track.wobble[low], wb = track.wobble[high]
            pose.wobble = FaceJelly(squash: wa.squash + (wb.squash - wa.squash) * k,
                                    lean: wa.lean + (wb.lean - wa.lean) * k)
        }
        if track.gazeVelX.count == count {
            pose.gazeSpeed = track.gazeVelX[low] + (track.gazeVelX[high] - track.gazeVelX[low]) * k
        }
        if track.lidsLeft.count == count {
            pose.lidsLeft = track.lidsLeft[low] + (track.lidsLeft[high] - track.lidsLeft[low]) * k
        }
        if track.lidsRight.count == count {
            pose.lidsRight = track.lidsRight[low] + (track.lidsRight[high] - track.lidsRight[low]) * k
        }
        return pose
    }

    /// C² quintic blend from `from` into `to` at `k` (angles the short way round).
    private static func mix(_ from: BotFacePose, _ to: BotFacePose, _ k: Double, acting: Bool) -> BotFacePose {
        var out = to
        out.body = from.body.mixedShortest(to.body, k)
        out.eyes = from.eyes.mixed(to.eyes, k)
        out.wobble = FaceJelly(squash: from.wobble.squash + (to.wobble.squash - from.wobble.squash) * k,
                               lean: from.wobble.lean + (to.wobble.lean - from.wobble.lean) * k)
        out.gazeSpeed = from.gazeSpeed + (to.gazeSpeed - from.gazeSpeed) * k
        out.lidsLeft = from.lidsLeft + (to.lidsLeft - from.lidsLeft) * k
        out.lidsRight = from.lidsRight + (to.lidsRight - from.lidsRight) * k
        out.phase = to.phase
        out.period = to.period
        out.once = to.once
        out.isActing = acting
        return out
    }
}
