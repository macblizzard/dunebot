# Dunebot — brand guide v1

## The idea
A dune with a face. The silhouette is a dune — long windward slope, crest off-centre, hard base — and it is
also a head. Nothing else: two eyes, no mouth, no antenna, no circuits.

The eyes are the brand's one expressive device. They are ember, and they double as the status light:
idle warm, thinking hotter, blocked red, done pale. One shape carries the identity and the state.

## Palette
| token | hex | use |
|---|---|---|
| night | `#0B1020` | app background, icon field |
| dusk | `#1B2440` | hairlines, rails |
| surface | `#0E1426` | cards |
| sand | `#E3B77F` | the body |
| sand-light | `#F8E3C0` | highlight on the windward slope |
| sand-deep | `#B87A44` | base, shadow side |
| ember | `#E07A3F` | eyes, accents, the full stop |
| ember-hot | `#F0904A` | thinking state |
| ember-deep | `#C4551F` | ember's shadow |
| cream | `#F5EFE6` | primary text |
| mute | `#8C7A63` | secondary text, captions |
| blocked | `#C0392B` | error state only |

Contrast: cream on night 17.8:1, sand on night 9.9:1, ember on night 6.4:1, mute on night 4.9:1.

Boot/splash background: every launch and splash surface — the Mac boot screen, the iPhone launch
screen and the app's own first-run splash — paints `night` (`#0B1020`, `--db-night`), the one value
the launch art's field is baked in; no boot or splash asset may bake any other background, and no view
may put a theme canvas behind the artwork.

The product's **chrome** is not this palette but a theme's: the eight palettes in
`Sources/DuneUI/Theme.swift` (`ThemeCatalog.all`, Midnight by default) are what a window, a page, a
bubble and a card are painted with, and the web app wears the same eight
(`Tools/release/web_tokens.py` prints them into `app.css`). So these twelve values are the **mark's**
palette — the artwork, the eyes, the launch field — and a theme's are the **surface's**. A brand
colour reaching application chrome is a bug; a theme colour reaching the mark is the same bug.

## Type
- **Display** Inter Display 600, `-0.02em` — wordmark, screen titles.
- **UI** Inter 400/500/600 — everything in the product.
- **Mono** JetBrains Mono — code, versions, paths.
- Scale 12 / 13 / 15 / 17 / 20 / 24 / 32 / 44. Nothing smaller than 12 in the product.

## Mark rules
- Clear space: half the icon's width on every side.
- Minimum size: 16 px, using `dune-icon-16.svg` (flat eyes, wider gap, no socket).
- On light backgrounds the body keeps sand and the eyes keep ember; never invert to black eyes.
- Icon grid: 1024 master, full-bleed square, the OS applies the mask.

## Motion
One ease, `cubic-bezier(0.22, 0.61, 0.36, 1)`, 0.18 s, everything. Idle is a slow breath — ≤2 % of size over 4 s.
Nothing bounces. Reduce Motion stops motion rather than shortening it.
The mark's eyes blink on the boot screen — a lid closes and reopens in ~150 ms, then nothing for several
seconds, now and then twice; the eyes are the only moving element, and the blink means nothing beyond
being alive. Under Reduce Motion the eyes stay open.

## Voice
Short declaratives. No exclamation marks. One idea per sentence. A bot says what it did and what it needs;
it never narrates feelings. Errors name the failure and the single next step.

## Assets
`master-square.svg` · `master-rounded.svg` · `icons/icon-*.png` + `Contents.json` · `lockup-horizontal.svg/.png`
· `splash-1290x2796.png` · `dune-icon-16.svg` · `dunebot-state-{idle,thinking,blocked,done}.svg` ·
`tokens.json` · `tokens.css`
