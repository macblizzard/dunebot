import Foundation

/// How wide a card in a transcript may draw.
///
/// A card is a column of reading, not a panel that fills the window. The transcript around it is
/// capped at `Tokens.conversationMeasure` (960 pt), which is right for prose and too wide for a
/// chart, a table, a tool's output or three numbers: past ~720 pt the lines get longer than an eye
/// likes and a bigger window only adds empty space at the ends of them. So every card stops growing
/// here and takes the width it is given when the window is narrower — the phone is already narrower
/// than this, so its cards stay edge to edge.
///
/// **One number, for every kind.** The cap used to live inside `BlocksCard` alone, which is why a
/// tool card, an approval, a draft email, a gen-UI board and an A2UI surface still stretched the
/// whole 960 pt column. It lives here now — in the module both card renderers already depend on —
/// and the app shells apply `View.cardColumn()` to every card they draw, so a new card kind cannot
/// arrive without a column unless its call site skips the modifier.
public enum CardMeasure {
    /// The widest a card is ever drawn, in points.
    public static let column: CGFloat = 720
}
