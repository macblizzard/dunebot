import SwiftUI

/// The blocks that speak, the blocks that act, and the one that stands in for a type this build does
/// not know.
///
/// The acting blocks — `actions`, `tiles` — send what the card names through `onSend`, which is the
/// same path a card's own button takes (`CardView` hands it a `Card.Action`). Where that path does
/// not exist — a read-only surface, a transcript that cannot post a turn — `onSend` is nil and every
/// one of them draws its own words as text, because a control that does nothing is worse than a
/// sentence that says what could have been pressed.

// MARK: - Callout

struct BlocksCalloutView: View {
    let callout: BlocksBlock.Callout
    let theme: CardTheme

    private var tone: String { (callout.tone ?? "info").lowercased() }

    private var tint: Color {
        switch tone {
        case "warn": return theme.danger
        case "tip": return theme.accent
        default: return theme.mutedInk
        }
    }

    private var symbol: String {
        switch tone {
        case "warn": return "exclamationmark.triangle"
        case "tip": return "sparkles"
        default: return "info.circle"
        }
    }

    var body: some View {
        BlocksPanel(theme: theme, fill: tint.opacity(0.09), radius: theme.radiusControl) {
            HStack(alignment: .top, spacing: 7) {
                Image(systemName: symbol)
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(tint)
                    .padding(.top, 2)
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 3) {
                    if let title = callout.title {
                        Text(verbatim: title)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(theme.ink)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    BlocksTextView(text: callout.text, theme: theme, size: 12.5)
                }
            }
        }
        .accessibilityElement(children: .contain)
    }
}

// MARK: - Actions

struct BlocksActionsView: View {
    let items: [BlocksBlock.ActionItem]
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    var body: some View {
        if items.isEmpty {
            EmptyView()
        } else if let onSend {
            HStack(spacing: 7) {
                ForEach(Array(items.prefix(3).enumerated()), id: \.offset) { _, item in
                    BlocksPressButton(label: item.label,
                                      prominent: item.label == items.first?.label,
                                      theme: theme) {
                        onSend(item.run)
                    }
                }
            }
            .padding(.top, 1)
        } else {
            // Read-only: what could be pressed, said.
            VStack(alignment: .leading, spacing: 3) {
                ForEach(Array(items.enumerated()), id: \.offset) { _, item in
                    HStack(spacing: 5) {
                        Image(systemName: "arrow.right")
                            .font(.system(size: 9, weight: .semibold))
                        Text(verbatim: item.label)
                            .font(.system(size: 12))
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    .foregroundStyle(theme.mutedInk)
                }
            }
        }
    }
}

/// One pressable label: the shape every acting block uses, so `actions`, `tiles`' footer and a
/// `button` atom are the same control.
struct BlocksPressButton: View {
    let label: String
    let prominent: Bool
    let theme: CardTheme
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(verbatim: label)
                .font(.system(size: 12, weight: .semibold))
                .lineLimit(1)
                .foregroundStyle(prominent ? theme.accentInk : theme.ink)
                .padding(.horizontal, 11)
                .padding(.vertical, 6)
                .frame(maxWidth: .infinity)
                .background(
                    RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                        .fill(prominent ? theme.accent : theme.canvas)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                        .strokeBorder(prominent ? theme.accent : theme.border, lineWidth: 1)
                )
                .contentShape(RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityLabel(Text(verbatim: label))
    }
}

// MARK: - Tiles

struct BlocksTilesView: View {
    let tiles: [BlocksBlock.Tile]
    let theme: CardTheme
    let onSend: ((String) -> Void)?

    private var columns: [GridItem] {
        [GridItem(.adaptive(minimum: 128), spacing: 8, alignment: .top)]
    }

    var body: some View {
        if tiles.isEmpty {
            EmptyView()
        } else if let onSend {
            LazyVGrid(columns: columns, alignment: .leading, spacing: 8) {
                ForEach(Array(tiles.enumerated()), id: \.offset) { _, tile in
                    Button {
                        // `run` sends; `ask` would fill a composer this surface does not own, so it
                        // travels as the same message rather than becoming a dead control.
                        if let run = tile.run {
                            onSend(run)
                        } else if let ask = tile.ask {
                            onSend(ask)
                        }
                    } label: {
                        tileBody(tile)
                    }
                    .buttonStyle(.plain)
                    .disabled(tile.run == nil && tile.ask == nil)
                    .accessibilityLabel(Text(verbatim: tile.title))
                }
            }
        } else {
            VStack(alignment: .leading, spacing: 6) {
                ForEach(Array(tiles.enumerated()), id: \.offset) { _, tile in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(verbatim: tile.title)
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(theme.ink)
                            .fixedSize(horizontal: false, vertical: true)

                        if let subtitle = tile.subtitle {
                            Text(verbatim: subtitle)
                                .font(.system(size: 11))
                                .foregroundStyle(theme.mutedInk)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(8)
                    .background(
                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                            .fill(theme.canvas)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                            .strokeBorder(theme.border, lineWidth: 1)
                    )
                }
            }
        }
    }

    private func tileBody(_ tile: BlocksBlock.Tile) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            if let url = tile.image {
                BlocksPicture(url: url, theme: theme, height: 74)
            } else {
                HStack(spacing: 5) {
                    BlocksIcon(name: tile.icon, theme: theme, size: 11, tint: theme.accent)
                    Text(verbatim: tile.title)
                        .font(.system(size: 12, weight: .semibold))
                        .foregroundStyle(theme.ink)
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                    Spacer(minLength: 0)
                }
            }

            if tile.image != nil {
                Text(verbatim: tile.title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(theme.ink)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }

            if let subtitle = tile.subtitle {
                Text(verbatim: subtitle)
                    .font(.system(size: 10.5))
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .fill(theme.canvas)
        )
        .overlay(
            RoundedRectangle(cornerRadius: theme.radiusControl, style: .continuous)
                .strokeBorder(theme.border, lineWidth: 1)
        )
    }
}

// MARK: - Images

struct BlocksImagesView: View {
    let images: BlocksBlock.Images
    let theme: CardTheme

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            if let title = images.title {
                BlocksHeadingView(text: title, theme: theme)
            }

            if images.images.isEmpty {
                Text(verbatim: "No pictures came with this answer.")
                    .font(.system(size: 11))
                    .foregroundStyle(theme.mutedInk)
                    .frame(maxWidth: .infinity, alignment: .leading)
            } else {
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(alignment: .top, spacing: 8) {
                        ForEach(Array(images.images.enumerated()), id: \.offset) { _, item in
                            VStack(alignment: .leading, spacing: 4) {
                                BlocksPicture(url: item.url, theme: theme, height: 118, showsWholePicture: true)
                                    .frame(width: 168)

                                if let caption = item.caption {
                                    Text(verbatim: caption)
                                        .font(.system(size: 10))
                                        .foregroundStyle(theme.mutedInk)
                                        .lineLimit(2)
                                        .frame(width: 168, alignment: .leading)
                                }

                                if let source = item.source {
                                    Text(verbatim: source)
                                        .font(.system(size: 9.5))
                                        .foregroundStyle(theme.mutedInk)
                                        .lineLimit(1)
                                        .frame(width: 168, alignment: .leading)
                                }
                            }
                        }
                    }
                    .padding(.vertical, 1)
                }
            }
        }
    }
}

// MARK: - Source

struct BlocksSourceView: View {
    let source: BlocksBlock.Source
    let theme: CardTheme

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 4) {
            if let url = source.url {
                Link(destination: url) {
                    Text(verbatim: source.text)
                        .font(.system(size: 10))
                        .foregroundStyle(theme.mutedInk)
                        .underline()
                        .lineLimit(2)
                        .multilineTextAlignment(.leading)
                }
            } else {
                Text(verbatim: source.text)
                    .font(.system(size: 10))
                    .foregroundStyle(theme.mutedInk)
                    .lineLimit(2)
                    .fixedSize(horizontal: false, vertical: true)
            }

            Spacer(minLength: 0)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

// MARK: - A file the host holds

/// One file the host holds. The card is a signpost, not a download: `Link` opens the host's signed
/// URL and the platform's own download saves the bytes, with the host's `Content-Disposition` and
/// `Range`. Nothing here fetches a file into memory, and no link is ever built here.
struct BlocksFileView: View {
    let file: BlocksBlock.FileBlock
    let theme: CardTheme

    private var detail: String? {
        let parts = [file.sizeText, file.mime, file.title].compactMap { $0 }
        return parts.isEmpty ? nil : parts.joined(separator: " · ")
    }

    var body: some View {
        BlocksPanel(theme: theme) {
            HStack(spacing: 10) {
                Image(systemName: "doc.fill")
                    .font(.system(size: 20))
                    .foregroundStyle(theme.mutedInk)

                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: file.name)
                        .font(.system(size: 12.5, weight: .semibold))
                        .foregroundStyle(theme.ink)
                        .lineLimit(2)
                    if let detail {
                        Text(verbatim: detail)
                            .font(.system(size: 10.5))
                            .foregroundStyle(theme.mutedInk)
                            .lineLimit(2)
                    }
                }

                Spacer(minLength: 6)

                Link(destination: file.url) {
                    HStack(spacing: 4) {
                        Image(systemName: "arrow.down.circle")
                            .font(.system(size: 10.5, weight: .semibold))
                        Text(verbatim: "Download")
                            .font(.system(size: 11, weight: .semibold))
                    }
                    .foregroundStyle(theme.accent)
                    .padding(.horizontal, 9)
                    .padding(.vertical, 5)
                    .background(Capsule().fill(theme.accent.opacity(0.12)))
                }
                .accessibilityLabel(Text(verbatim: "Download \(file.name)"))
            }
        }
    }
}

// MARK: - A type this build does not know

/// The fallback: a block this build cannot draw, drawn anyway.
///
/// The spec's rule is "never an empty space, never a crash". So the block's own name and the first
/// text it carries are drawn as a quiet card, and the raw JSON stays on the model (`BlocksBlock`
/// carries `type` and `raw`) for a newer build or a log. This is the arm a newer bot's `hologram`
/// block lands in — readable, obviously not drawn, and never silently missing.
struct BlocksUnknownView: View {
    let type: String
    let raw: String
    let summary: String
    let theme: CardTheme

    private var line: String {
        summary.isEmpty ? "A block this version of Dunebot cannot draw." : summary
    }

    var body: some View {
        BlocksPanel(theme: theme, fill: theme.canvas, radius: theme.radiusControl) {
            HStack(alignment: .top, spacing: 7) {
                Image(systemName: "square.dashed")
                    .font(.system(size: 11, weight: .semibold))
                    .foregroundStyle(theme.mutedInk)
                    .padding(.top, 2)
                    .accessibilityHidden(true)

                VStack(alignment: .leading, spacing: 3) {
                    Text(verbatim: line)
                        .font(.system(size: 12))
                        .foregroundStyle(theme.ink)
                        .fixedSize(horizontal: false, vertical: true)

                    Text(verbatim: type.isEmpty ? "A newer Dunebot may draw this." : "A newer Dunebot may draw this `\(type)` block.")
                        .font(.system(size: 10))
                        .foregroundStyle(theme.mutedInk)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        // The raw block is the block's own JSON, so a reader who knows the format can see what was
        // written. It is text: nothing here parses it.
        .accessibilityLabel(Text(verbatim: line))
    }
}
