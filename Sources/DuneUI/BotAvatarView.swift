import DuneKit
import QuartzCore
import SwiftUI

/// The sizes a face is drawn at on more than one surface, so they are stated once.
public enum BotAvatarSize {
    /// The face beside a settings surface's title — the Mac bot-settings sheet's header and the
    /// iPhone settings screen's principal toolbar item, which are the same idea on two platforms.
    public static let settingsHeader: CGFloat = 26
}

/// A bot's face: one of the eight shipped bodies, the same two bar eyes on every one, and the
/// activity the bot is in drawn as motion.
///
/// ## Adopting it
///
/// Every surface that draws a bot's face uses this view, and every one of them hands over the same
/// three things: the bot's id, what it is doing, and the size it draws at.
///
/// ```swift
/// BotAvatarView(identity: bot.id,
///               color: faces[bot.id]?.raw,          // the stored `#RRGGBB::shape_N`, or nil
///               activity: model.activity(forBot: bot.id),
///               size: metrics.avatar,
///               animates: model.activity(forBot: bot.id) != .idle)
/// ```
///
/// The activity is never derived in a view. `BotActivityTracker` (in `DuneKit`) reduces the
/// gateway's own events to one per bot, and `AppModel.activity(forBot:)` is the single accessor both
/// shells read; a view that re-derived it from `isStreaming` and a tool name would be a second copy
/// of the precedence rules, which is how the roster and the chat header start disagreeing.
///
/// Both compile against `DuneUI` alone for everything but the activity value, which lives in
/// `DuneKit` — the one vocabulary the wire layer and the design system share.
///
/// **The stored avatar is not an argument.** A bot that has chosen a face draws it on every
/// surface, and the surface does not have to know: `EnvironmentValues.botAvatars` carries the host's
/// map (`BotAvatarLibrary`), injected once at each app's root, and this view resolves
/// `definition ?? environment.botAvatars[identity]`. The `definition:` parameter remains for a
/// preview or an editor drawing a face the host does not have yet.
///
/// **A face changes when a surface adopts this.** The shape and colour derive from the reference's
/// palette (eleven colours) with the reference's hash. A surface that must keep a stored face passes
/// `color:` with the stored value (the reference's `#RRGGBB` or `#RRGGBB::shape_N`) and leaves the id
/// to pick the shape — or passes both, and nothing is derived. That is what `BotFaceChoice` stores.
///
/// One case needs a second line: a stored `data:image/…` value resolves to `isImage == true`, and its
/// picture stays the caller's to draw —
///
/// ```swift
/// let face = BotAvatarIdentity.resolve(identity: bot.id, explicitColor: bot.color)
/// if face.isImage {
///     PhotoAvatar(...)                       // the existing renderer
///         .overlay(face)   // no ring: the face itself is the signal
/// } else {
///     BotAvatarView(identity: bot.id, color: bot.color, activity: activity, size: 32)
/// }
/// ```
///
/// — which is why the face and the picture are drawn by different code.
///
/// ## What it draws
///
/// The body is filled with the bot's palette colour, the eyes are cut out in the page colour unless
/// the body is nearly white or black (`BotAvatarPalette.eyeTone`), and the **state is drawn as
/// motion**: the body breathes (and bobs while writing) while the eyes and lids run that state's
/// authored track — sweeps while reading, dips while writing, a look up while thinking, side
/// glances on the computer — with a scheduled blink. This is the reference's own model
/// (`logoAvatarFrame`), not an approximation of it: its shipped faces are near-still bodies with very
/// active eyes, not spinning rings. Below 24 pt, under Reduce Motion, or when `animates` is false,
/// the face holds still.
///
/// **The acting is an authored routine engine** (`BotFaceMotion`, `BotFacePlayer`): each activity
/// maps to a mood (`BotMood`), a mood is a spring-smoothed script of key poses over time, and the
/// player blends into it, loops it, plays a once-only mood once, and eases back to rest when the act
/// ends — with a jelly wobble following the body's own motion. The renderer (`BotFaceShape`) then
/// draws the body under that transform and the eyes under the engine's eye formulas.
///
/// **A bot with a generated avatar wears the same acting.** The drawn branch (`drawnBody`) draws
/// `OpenBotAvatarView` inside the same stage and wobble transforms, and hands the engine's eye pose
/// down through `eyeOverride:`.
public struct BotAvatarView: View {
    /// The bot's id. The colour and the shape are both derived from it when nothing is stored.
    public var identity: String
    /// The stored `bots.color` value: `#RRGGBB`, `#RRGGBB::shape_N`, a palette id or name, or a
    /// `data:image/…` URL. `nil` means "derive it from the id".
    public var color: String?
    /// What the bot is doing. See `BotAvatarActivity.from(status:toolNames:composing:thinking:background:)`.
    public var activity: BotAvatarActivity
    /// The avatar's side, in points. Any size; the artwork is vector.
    public var size: CGFloat
    /// Static, as the system's Reduce Motion asks. The environment value also stops the motion.
    public var reduceMotion: Bool
    /// Whether this avatar may move at all, separate from Reduce Motion. A long bot list passes
    /// `false` for its idle rows, which is the difference between one face rebuilding per frame and
    /// twenty.
    public var animates: Bool
    /// Kept for source compatibility. The acting engine has no hover greeting: an idle face rests
    /// until its activity changes, so the pointer on a row no longer starts a second motion clock.
    public var wakesOnHover: Bool
    /// The size at which this face starts moving. Defaults to the house floor; a surface where the
    /// face *is* the status (the working row) passes `0` so even a 16 pt icon moves.
    public var animatingFrom: Double
    /// Spoken label, e.g. the bot's name. Without one the avatar is hidden from the accessibility
    /// tree — it is decoration beside a name that is already read out.
    public var label: String?
    /// The colour the eyes are cut out in. Defaults to the page (`Tokens.canvas`).
    public var pageBackground: Color?
    /// The bot's own generated avatar, when it has one (`BotAvatarDocument`). A bot with a definition
    /// draws that instead of the shape-and-palette face — the whole row, header and pet follow this
    /// one branch, so no two surfaces can disagree about which face a bot wears.
    ///
    /// Almost nothing passes this. The stored avatar arrives through the environment
    /// (`EnvironmentValues.botAvatars`, injected once at each app's root), so a call site that knows
    /// only the bot's id still draws the face the bot chose; the parameter exists for a preview or an
    /// editor that is drawing a definition the host does not have yet.
    public var definition: BotAvatarDefinition?
    /// The definition's colour: `#RRGGBB`, or nil for the house colour. Only read beside an explicit
    /// `definition:` — a stored definition brings its own stored colour with it.
    public var avatarColor: String?
    /// The whole stored face — body, colour **and material** — when the caller already holds it.
    ///
    /// This is the third door through the same resolution, and it exists for one shape of caller:
    /// a surface that was *handed* a document (the settings sheet's own `botAvatars` entry, or the
    /// living draft the avatar editor is previewing) and must draw exactly that, without depending
    /// on `environment.botAvatars` being in scope. A sheet is the case that made it necessary: the
    /// library is injected at the app's roots, and a presented surface that never sees it fell back
    /// to the shape face — or, for a bot whose only face is a drawn document, to nothing at all.
    ///
    /// Precedence is `document` → `definition` → the environment. `definition`/`avatarColor` stay
    /// for a preview; this carries the material they cannot.
    public var document: BotAvatarDocument?
    /// Draw the shape-and-palette face even when the environment holds a drawn avatar for this id.
    ///
    /// One caller: the Avatar tab's Classic row, which is offering the family the bot is *not* on.
    /// Its swatches must show what a classic face looks like, and this bot's stored definition would
    /// otherwise win the resolution and draw the avatar the person is choosing to leave. It is a
    /// comparison, not a second face system — every other surface still takes the stored avatar.
    public var ignoresStoredAvatar: Bool

    @Environment(\.botAvatars) private var avatarLibrary

    @Environment(\.accessibilityReduceMotion) private var systemReduceMotion
    /// Backgrounded windows keep their faces still: the Mac target had no such gate, so a minimised
    /// conversation went on redrawing 30 times a second behind another app.
    @Environment(\.scenePhase) private var scenePhase
    /// The app's own motion switch (Settings → Appearance). Read here rather than sampled in a
    /// helper so flipping it redraws the faces that are on screen.
    @AppStorage(BotAvatarMotion.defaultsKey) private var appAllowsMotion = true

    /// The face's acting player: mood in, pose out (`BotFacePlayer`). A class held in `@State`, so
    /// its bookkeeping across ticks never mutates SwiftUI state during a body pass.
    @State private var player = BotFacePlayer()

    public init(identity: String,
                color: String? = nil,
                activity: BotAvatarActivity = .idle,
                size: CGFloat = 36,
                reduceMotion: Bool = false,
                animates: Bool = true,
                wakesOnHover: Bool = false,
                animatingFrom: Double = BotAvatarMotion.minimumAnimatingSize,
                label: String? = nil,
                pageBackground: Color? = nil,
                definition: BotAvatarDefinition? = nil,
                avatarColor: String? = nil,
                document: BotAvatarDocument? = nil,
                ignoresStoredAvatar: Bool = false) {
        self.identity = identity
        self.color = color
        self.activity = activity
        self.size = size
        self.reduceMotion = reduceMotion
        self.animates = animates
        self.wakesOnHover = wakesOnHover
        self.animatingFrom = animatingFrom
        self.label = label
        self.pageBackground = pageBackground
        self.definition = definition
        self.avatarColor = avatarColor
        self.document = document
        self.ignoresStoredAvatar = ignoresStoredAvatar
    }

    /// The fixed inks for the two bodies that are too pale or too dark for a cut-out. The reference
    /// picks whichever of the page's own two colours contrasts with the body; the app's page colours
    /// are dynamic, so the bars are pinned to the two ends of the same scale instead — which is what
    /// the reference resolves to on a light page, and the right answer on a dark one.
    static let darkEyeInk = Color(red: 0.04, green: 0.04, blue: 0.05)
    static let lightEyeInk = Color.white

    public var body: some View {
        Group {
            if let face = self.face {
                // The generated avatar draws itself, in its own volume; the shape-and-palette face below
                // is untouched, which is what keeps a bot without one looking exactly as it did.
                drawnBody(face)
            } else {
                shapeBody
            }
        }
    }

    /// The generated avatar, acted by the same engine as the shape face: the routine's body
    /// transform and jelly bend wrap its drawing, and the engine's eye pose travels down through
    /// `eyeOverride:` so its eyes blink and look in step with the classic face.
    ///
    /// Under Reduce Motion, with `animates` false, in a background window or below `animatingFrom`,
    /// `moves` is false: the drawn avatar keeps its own resting drawing and the timeline pauses.
    private func drawnBody(_ face: BotAvatarDocument) -> some View {
        let resolved = BotAvatarIdentity.resolve(identity: identity, explicitColor: face.color)
        let reduce = reduceMotion || systemReduceMotion
        // A once-only mood (a finished turn, a failure) plays even though activity.isAnimated is
        // false for those two — the old resting rule would keep it from ever starting.
        let wantOnce = BotMood.mood(for: activity)?.once == true
        let moves = BotAvatarMotion.allows(activity: activity,
                                           reduceMotion: reduce,
                                           animates: animates && appAllowsMotion
                                               && scenePhase == .active,
                                           size: size,
                                           minimumSize: animatingFrom)
            || (wantOnce && animates && appAllowsMotion && scenePhase == .active && !reduce
                && Double(size) >= animatingFrom)
        let seed = BotAvatarHash.identitySeed(for: resolved.identity)
        let facing = seed % 2 == 0 ? 1 : -1
        let state = OpenBotAvatarStateChoice(activity: activity)
        let interval: Double = moves && (BotMood.mood(for: activity) != nil || player.isSettling)
            ? 1.0 / 60.0 : 1.0 / 10.0

        return TimelineView(.animation(minimumInterval: interval, paused: !moves)) { context in
            let time = context.date.timeIntervalSinceReferenceDate
            let pose = moves
                ? player.frame(at: time, activity: activity, seed: seed, facing: facing,
                               reduceMotion: reduce)
                : BotFacePose()
            let stage = BotFaceShape.stageTransform(pose.body, side: Double(size))
            let bend = BotFaceShape.bendTransform(pose.wobble)
            let shut = pose.isStill
                ? min(max(pose.eyes.lids, 0), 1)
                : (pose.lidsLeft + pose.lidsRight) / 2
            let wideBoost = min(max(pose.eyes.wide, 0), 1) * 0.16
            let eyes = BotAvatarEyePose(offsetX: pose.eyes.x * 0.24,
                                        offsetY: pose.eyes.y * 0.24,
                                        scaleX: 1 + 0.10 * shut,
                                        scaleY: max(0.08, (1 + wideBoost) * (1 - 0.90 * shut)))

            OpenBotAvatarView(definition: face.definition,
                              color: face.color,
                              material: face.material,
                              state: state,
                              mood: OpenBotAvatarState.mood(for: activity),
                              size: size,
                              animates: animates && appAllowsMotion,
                              reduceMotion: reduceMotion,
                              animatingFrom: animatingFrom,
                              label: label,
                              eyeOverride: moves ? OpenBotAvatarEyeOverride(eyes: eyes) : nil)
                .projectionEffect(ProjectionTransform(CATransform3DConcat(stage, bend)))
        }
    }

    /// The face this view draws: the definition it was handed (a preview, the editor), else what the
    /// environment says the host stores for this bot.
    ///
    /// One resolution for every surface. Before this, four call sites passed the stored definition
    /// and twelve did not, so a bot's new avatar appeared in its header and its old one in Settings,
    /// in the bot panel and in every list row — the report that started this. A caller's `color:` is
    /// deliberately *not* consulted when the definition came from the host: the stored colour
    /// belongs to the stored body, and a stale `bots.color` must not repaint a newer face.
    private var face: BotAvatarDocument? {
        // A document the caller already resolved — the settings sheet's own stored entry, or the
        // draft the editor is drawing right now. It wins over everything: the caller is telling this
        // view *which* face to draw, and the material travels with it.
        if let document { return document }
        if let definition {
            return BotAvatarDocument(definition: definition, color: avatarColor)
        }
        // The editor's Classic row is the one caller that asks for the *other* family; everywhere
        // else `false` and the stored avatar wins, as it must.
        if ignoresStoredAvatar { return nil }
        return avatarLibrary[identity]
    }

    private var shapeBody: some View {
        let resolved = BotAvatarIdentity.resolve(identity: identity, explicitColor: color)
        let reduce = reduceMotion || systemReduceMotion
        // A once-only mood (a finished turn, a failure) plays even though activity.isAnimated is
        // false for those two — the old resting rule would keep it from ever starting.
        let wantOnce = BotMood.mood(for: activity)?.once == true
        let moves = BotAvatarMotion.allows(activity: activity,
                                           reduceMotion: reduce,
                                           animates: animates && appAllowsMotion
                                               && scenePhase == .active,
                                           size: size,
                                           minimumSize: animatingFrom)
            || (wantOnce && animates && appAllowsMotion && scenePhase == .active && !reduce
                && Double(size) >= animatingFrom)
        let seed = BotAvatarHash.identitySeed(for: resolved.identity)
        let facing = seed % 2 == 0 ? 1 : -1

        // Built once per body evaluation, not once per tick: the shape's arcs were being re-rastered
        // every frame inside the timeline closure (`A8_mark_constmask` in Tinker's sample).
        let facePath = resolved.shape.path(inSide: size)
        let interval: Double = moves && (BotMood.mood(for: activity) != nil || player.isSettling)
            ? 1.0 / 60.0 : 1.0 / 10.0

        return TimelineView(.animation(minimumInterval: interval, paused: !moves)) { context in
            let time = context.date.timeIntervalSinceReferenceDate
            let pose = moves
                ? player.frame(at: time, activity: activity, seed: seed, facing: facing,
                               reduceMotion: reduce)
                : BotFacePose()
            content(resolved: resolved, facePath: facePath, pose: pose)
        }
        .frame(width: size, height: size)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(accessibilityText(resolved: resolved))
        .accessibilityHidden(label == nil)
    }

    // MARK: - Layers

    @ViewBuilder
    private func content(resolved: BotAvatarIdentity,
                         facePath: Path,
                         pose: BotFacePose) -> some View {
        ZStack {
            if resolved.isImage {
                // A photo avatar is the caller's to draw. An empty face is the honest placeholder
                // for a shape module.
                Color.clear
            } else {
                BotFaceShape(facePath: facePath,
                             bodyColor: resolved.color.color,
                             eyeInk: eyeInk(bodyHex: resolved.color.hex),
                             size: size,
                             pose: pose,
                             geometry: BotAvatarGeometry.shipped)
            }
        }
        .frame(width: size, height: size)
    }

    private func eyeInk(bodyHex: String) -> Color {
        switch BotAvatarPalette.eyeTone(forBody: bodyHex) {
        case .page: return pageBackground ?? Tokens.canvas
        case .dark: return Self.darkEyeInk
        case .light: return Self.lightEyeInk
        }
    }

    private func accessibilityText(resolved: BotAvatarIdentity) -> String {
        let name = label ?? ""
        let state = activity.accessibilityDescription
        return name.isEmpty ? state : "\(name), \(state)"
    }
}

/// The ring a bot used to wear while it was doing something.
///
/// **Nothing draws this any more.** The reference's shipped faces carry no ring at all — its bots
/// act through eyes and body, one motion per state — and the half-circle turning around a working
/// face was ours, not theirs. The type is kept only because it is public API; deleting it is a
/// separate, deliberate break.
///
/// Public because a photo avatar needs it too: the reference draws the same ring around a picture,
/// and a caller that renders an image itself can lay this over it. The geometry is the reference's —
/// a 48-unit box, radius 22, stroke 3.2, a 45-unit arc and a comet head at the tip — inset four
/// points around the avatar.
public struct BotAvatarRing: View {
    public var size: CGFloat
    public var tint: Color
    /// Whether the ring is drawn at all. The reference fades it over 180 ms, which this matches.
    public var active: Bool
    /// Whether it turns. Its turn is 1.2 s, the reference's `rakazo-avatar-spin`.
    public var spinning: Bool

    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(size: CGFloat, tint: Color, active: Bool, spinning: Bool = true) {
        self.size = size
        self.tint = tint
        self.active = active
        self.spinning = spinning
    }

    public var body: some View {
        let ringSide = size + 8
        let unit = ringSide / 48
        let turns = spinning && !reduceMotion
        // A 45-unit arc of a radius-22 circle: 45 / (2π · 22).
        let arc = 45.0 / (2 * Double.pi * 22)

        TimelineView(.animation(minimumInterval: BotAvatarMotion.frameInterval, paused: !turns)) { context in
            let angle = turns ? angle(at: context.date) : 0
            ZStack {
                Circle()
                    .trim(from: 0, to: arc)
                    .stroke(
                        LinearGradient(
                            stops: [
                                .init(color: .white, location: 0),
                                .init(color: tint.opacity(0.9), location: 0.6),
                                .init(color: tint.opacity(0), location: 1),
                            ],
                            startPoint: .topLeading,
                            endPoint: .bottomTrailing
                        ),
                        style: StrokeStyle(lineWidth: 3.2 * unit, lineCap: .round)
                    )
                    .rotationEffect(.degrees(-90))
                    // Inset 2 of the 48 units: the reference's circle is r=22 in a 48-unit box.
                    .padding(2 * unit)

                Circle()
                    .fill(.white)
                    .frame(width: 5.6 * unit, height: 5.6 * unit)
                    .offset(x: 19 * unit)
            }
            .frame(width: ringSide, height: ringSide)
            .rotationEffect(.degrees(angle))
        }
        .opacity(active ? 1 : 0)
        .animation(.easeInOut(duration: 0.18), value: active)
        .allowsHitTesting(false)
        .accessibilityHidden(true)
    }

    /// Where in the 1.2 s turn this instant is.
    ///
    /// The cycle is the reference's (`rakazo-avatar-spin`, 1.2 s infinite). Its timing function is
    /// `cubic-bezier(0.4, 0, 0.2, 1)`, which eases *within* every turn; this port turns linearly
    /// instead, because a ring that slows to a stop and starts again once a second reads as a stutter
    /// rather than as work in progress. Same cycle, one deliberate difference in the curve.
    private func angle(at date: Date) -> Double {
        let turns = date.timeIntervalSinceReferenceDate / BotAvatarMotion.workingRingDuration
        return (turns - turns.rounded(.down)) * 360
    }
}

#if DEBUG
#Preview("Bot avatar · shapes") {
    VStack(spacing: 20) {
        HStack(spacing: 14) {
            ForEach(BotAvatarShape.shipped) { shape in
                BotAvatarView(identity: shape.id, color: "#A97EFE::shape_\(BotAvatarShape.index(of: shape.kind))", size: 44)
            }
        }
        HStack(spacing: 14) {
            ForEach([BotAvatarActivity.idle, .thinking, .reading, .working, .computer, .waiting, .blocked, .done], id: \.self) { activity in
                BotAvatarView(identity: "research", activity: activity, size: 40)
            }
        }
        HStack(spacing: 14) {
            ForEach([16.0, 24.0, 32.0, 56.0, 96.0], id: \.self) { side in
                BotAvatarView(identity: "nightly-build", activity: .working, size: side)
            }
        }
    }
    .padding(24)
    .background(Tokens.canvas)
    .preferredColorScheme(.dark)
}
#endif
