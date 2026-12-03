import SwiftUI

/// The atoms: the nine smallest blocks, and the two text helpers every bigger block uses.
///
/// An atom is drawn, never interpreted. `text` is the one block with any formatting in it at all, and
/// the spec allows exactly one thing — `**bold**` — so it is parsed into plain runs of `Text` here
/// rather than handed to a markdown renderer. That matters for more than tidiness: a bot-supplied
/// string must never become markup, and a run of `Text(verbatim:)` cannot.

// MARK: - Bold

/// One run of a sentence: the words, and whether they were between `**`.
struct BlocksRun: Equatable {
    let text: String
    let bold: Bool
}

enum BlocksInline {
    /// `**bold**` into runs. A marker that never closes keeps its asterisks: a bot that wrote one
    /// star meant one star, and losing it would change the sentence.
    static func runs(_ text: String) -> [BlocksRun] {
        guard text.contains("**") else {
            return text.isEmpty ? [] : [BlocksRun(text: text, bold: false)]
        }

        var pieces = text.components(separatedBy: "**")
        // `pieces.count - 1` markers. An odd number means the last one never closed, so the last two
        // pieces go back together with their asterisks.
        if (pieces.count - 1) % 2 == 1, pieces.count >= 2 {
            let tail = pieces.removeLast()
            let previous = pieces.removeLast()
            pieces.append(previous + "**" + tail)
        }

        var runs: [BlocksRun] = []
        for (index, piece) in pieces.enumerated() where !piece.isEmpty {
            runs.append(BlocksRun(text: piece, bold: index % 2 == 1))
        }
        if runs.isEmpty {
            runs.append(BlocksRun(text: text, bold: false))
        }
        return runs
    }

    /// The sentence as one `Text`, bold runs marked. Concatenation rather than an attributed string:
    /// no attribute syntax is parsed anywhere in this renderer.
    static func text(_ text: String, size: CGFloat, ink: Color) -> Text {
        let runs = runs(text)
        guard !runs.isEmpty else { return Text(verbatim: "") }
        return runs.reduce(Text(verbatim: "")) { composed, run in
            composed + Text(verbatim: run.text).fontWeight(run.bold ? .semibold : .regular)
        }
        .font(.system(size: size))
        .foregroundColor(ink)
    }
}

/// A paragraph of the answer, with the spec's one bit of formatting.
struct BlocksTextView: View {
    let text: String
    let theme: CardTheme
    var size: CGFloat = 13

    var body: some View {
        BlocksInline.text(text, size: size, ink: theme.ink)
            .lineSpacing(3)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - Heading

struct BlocksHeadingView: View {
    let text: String
    let theme: CardTheme

    var body: some View {
        Text(verbatim: text)
            .font(.system(size: 13.5, weight: .semibold))
            .foregroundStyle(theme.ink)
            .fixedSize(horizontal: false, vertical: true)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.top, 1)
            .accessibilityAddTraits(.isHeader)
    }
}

// MARK: - Stat

struct BlocksStatView: View {
    let stat: BlocksBlock.Stat
    let theme: CardTheme

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(verbatim: stat.label)
                .font(.system(size: 10.5, weight: .medium))
                .textCase(.uppercase)
                .tracking(0.5)
                .foregroundStyle(theme.mutedInk)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)

            HStack(alignment: .firstTextBaseline, spacing: 3) {
                Text(verbatim: stat.value)
                    .font(.system(size: 20, weight: .semibold))
                    .monospacedDigit()
                    .foregroundStyle(theme.ink)
                    .lineLimit(1)

                if let unit = stat.unit {
                    Text(verbatim: unit)
                        .font(.system(size: 11))
                        .foregroundStyle(theme.mutedInk)
                        .lineLimit(1)
                }
            }

            if let change = stat.change {
                BlocksChangeChip(change: change, unit: stat.changeUnit, theme: theme)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .accessibilityElement(children: .combine)
    }
}

/// A signed change, with the arrow and the colour agreeing with the sign. The number is spoken as
/// well as drawn, so the chip is never only a colour.
struct BlocksChangeChip: View {
    let change: Double
    let unit: String?
    let theme: CardTheme

    private var tint: Color {
        if change > 0 { return theme.accent }
        if change < 0 { return theme.danger }
        return theme.mutedInk
    }

    private var suffix: String {
        unit == "pt" ? " pt" : (unit == "%" ? "%" : "")
    }

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: change < 0 ? "arrow.down.right" : (change > 0 ? "arrow.up.right" : "minus"))
                .font(.system(size: 8.5, weight: .bold))

            Text(verbatim: BlocksFormat.change(change) + suffix)
                .font(.system(size: 10.5, weight: .semibold))
                .monospacedDigit()
                .lineLimit(1)
        }
        .foregroundStyle(tint)
        .padding(.horizontal, 6)
        .padding(.vertical, 2)
        .background(Capsule().fill(tint.opacity(0.12)))
        .accessibilityLabel(Text(verbatim: "Change \(BlocksFormat.change(change))\(suffix)"))
    }
}

// MARK: - Divider

struct BlocksDividerView: View {
    let theme: CardTheme

    var body: some View {
        Rectangle()
            .fill(theme.border)
            .frame(height: 1)
            .frame(maxWidth: .infinity)
            .accessibilityHidden(true)
    }
}

// MARK: - Badge

struct BlocksBadgeView: View {
    let badge: BlocksBlock.Badge
    let theme: CardTheme

    private var good: Bool { (badge.tone ?? "").lowercased() == "good" }
    private var warn: Bool { (badge.tone ?? "").lowercased() == "warn" }

    private var tint: Color {
        if good { return theme.accent }
        if warn { return theme.danger }
        return theme.mutedInk
    }

    var body: some View {
        Text(verbatim: badge.text)
            .font(.system(size: 10.5, weight: .semibold))
            .lineLimit(1)
            .foregroundStyle(tint)
            .padding(.horizontal, 8)
            .padding(.vertical, 3)
            .background(Capsule().fill(tint.opacity(0.12)))
            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
            .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - Link

struct BlocksLinkView: View {
    let link: BlocksBlock.Link
    let theme: CardTheme

    var body: some View {
        Link(destination: link.url) {
            HStack(spacing: 5) {
                Image(systemName: "arrow.up.right")
                    .font(.system(size: 9.5, weight: .semibold))

                Text(verbatim: link.text)
                    .font(.system(size: 12))
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
            .foregroundStyle(theme.accent)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .accessibilityLabel(Text(verbatim: link.text))
    }
}

// MARK: - Button

/// One button. `run` sends its text through the card's own action path; `url` opens a link; on a
/// surface that cannot send, the label is drawn as text rather than as a control that does nothing.
struct BlocksButtonView: View {
    let button: BlocksBlock.Button
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    var body: some View {
        if let url = button.url, button.run == nil {
            Link(destination: url) {
                label(foreground: theme.accent, fill: theme.accent.opacity(0.12))
            }
            .accessibilityLabel(Text(verbatim: button.label))
        } else if let run = button.run, let onSend {
            Button {
                onSend(run)
            } label: {
                label(foreground: theme.ink, fill: theme.canvas)
            }
            .buttonStyle(.plain)
            .accessibilityLabel(Text(verbatim: button.label))
        } else {
            HStack(spacing: 5) {
                Image(systemName: "arrow.right")
                    .font(.system(size: 9.5, weight: .semibold))
                Text(verbatim: button.label)
                    .font(.system(size: 12))
            }
            .foregroundStyle(theme.mutedInk)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
    }

    private func label(foreground: Color, fill: Color) -> some View {
        Text(verbatim: button.label)
            .font(.system(size: 12, weight: .semibold))
            .lineLimit(1)
            .foregroundStyle(foreground)
            .padding(.horizontal, 11)
            .padding(.vertical, 6)
            .frame(maxWidth: .infinity)
            .background(
                RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous).fill(fill)
            )
            .overlay(
                RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                    .strokeBorder(theme.border, lineWidth: 1)
            )
            .contentShape(RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous))
    }
}

// MARK: - Bar

struct BlocksBarView: View {
    let bar: BlocksBlock.Bar
    let theme: CardTheme

    private var ceiling: Double {
        guard let max = bar.max, max > 0 else { return 100 }
        return max
    }

    private var fraction: Double {
        guard ceiling > 0 else { return 0 }
        return min(1, max(0, bar.value / ceiling))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(verbatim: bar.label)
                    .font(.system(size: 11.5))
                    .foregroundStyle(theme.ink)
                    .lineLimit(1)

                Spacer(minLength: 0)

                Text(verbatim: BlocksFormat.display(bar.value) + (bar.unit.map { " " + $0 } ?? ""))
                    .font(.system(size: 11, weight: .medium))
                    .monospacedDigit()
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(1)
            }

            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(theme.canvas)
                    Capsule()
                        .fill(theme.accent)
                        .frame(width: max(2, geometry.size.width * CGFloat(fraction)))
                }
            }
            .frame(height: 6)
            .overlay(Capsule().strokeBorder(theme.border, lineWidth: 1))
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: "\(bar.label): \(BlocksFormat.display(bar.value)) of \(BlocksFormat.display(ceiling))"))
    }
}

// MARK: - Image

/// A real picture from the card's own https URL, through the one image path this target has
/// (`CardImageLoader`, which shares the transcript's cache). No URL, or bytes that are not a picture:
/// the caption is drawn and the space is not left looking like a broken image.
struct BlocksImageView: View {
    let image: BlocksBlock.ImageBlock
    let theme: CardTheme
    var height: CGFloat = 180

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let url = image.url {
                BlocksPicture(url: url, theme: theme, height: height, showsWholePicture: true)
            }

            if let caption = image.caption {
                Text(verbatim: caption)
                    .font(.system(size: 10.5))
                    .foregroundStyle(theme.mutedInk)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
        }
    }
}

/// One remote picture, decoded off the shared loader.
struct BlocksPicture: View {
    let url: URL
    let theme: CardTheme
    var height: CGFloat = 160
    /// `true` when the picture *is* the content — a photo block, a gallery strip — and the reader
    /// should see the whole frame at its own aspect ratio, letterboxed inside the slot.
    ///
    /// `false` for a thumbnail (a list row's 44×30, a tile's 74 pt), where the slot is the shape and
    /// a crop reads better than two bands of empty card.
    var showsWholePicture: Bool = false

    @State private var picture: CardImage?
    @State private var failed = false

    private var shape: RoundedRectangle {
        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
    }

    var body: some View {
        Group {
            if let picture {
                // Its own aspect ratio either way — `fill` crops, it never stretches — and the card's
                // column is the bound, so a picture cannot pull the card wider than the column.
                if showsWholePicture {
                    picture.image
                        .resizable()
                        .scaledToFit()
                } else {
                    picture.image
                        .resizable()
                        .scaledToFill()
                }
            } else {
                ZStack {
                    theme.canvas
                    if failed {
                        Image(systemName: "photo")
                            .font(.system(size: 16, weight: .regular))
                            .foregroundStyle(theme.mutedInk)
                    } else {
                        ProgressView()
                            .controlSize(.mini)
                            .scaleEffect(0.7)
                    }
                }
            }
        }
        .frame(maxWidth: .infinity)
        .frame(height: height)
        .clipped()
        .clipShape(shape)
        .overlay(shape.strokeBorder(theme.border, lineWidth: 1))
        .task(id: url) {
            picture = await CardImageLoader.image(for: url)
            failed = picture == nil
        }
        .accessibilityLabel(Text(verbatim: "Picture"))
    }
}
