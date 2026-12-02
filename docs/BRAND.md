# Brand: the mark in practice

The identity is one shape — **a dune that is also a head**. Long windward slope, crest off-centre,
hard base. Two eyes and nothing else. Everything here is a rule an implementation can be held to;
the palette, type ramp, motion and voice live in [`brand/brand.md`](brand/brand.md), and
[`brand/tokens.json`](brand/tokens.json) is the machine-readable copy of them.

## The mark

- **One silhouette.** The dune *is* the head. There is no separate head shape sitting on a dune, and
  no second shape beside it.
- **Two eyes, no face furniture.** No mouth, no nose, no brows, no cheeks. The eyes are the only
  expressive device in the product.
- **Eyes keep their own colour.** Ember on sand, on light, on dark. They are never black, never
  white, and never inverted — inverting them turns the character into a mask and the state colours
  stop reading.
- **Clear space:** half the icon's width on every side. Nothing enters it — not a badge, not a
  notification dot, not a label.
- **Minimum size:** 16 px, and at 16 px use the flat cut (`icons/icon-16.png` — flat eyes, wider gap,
  no socket). Below 16 px the eyes disappear and the mark becomes a smudge.
- **Icon grid:** a 1024 full-bleed master; the operating system applies the mask. Do not bake a
  rounded corner, a drop shadow or a bezel into the artwork — `master-rounded.svg` exists for the
  places that want the round, and it is the only variant that carries one.
- **The wordmark** is set in Inter Display 600 at `-0.02em`, and is only ever the lockup — mark plus
  word, never the word alone in a place the mark could go.

## The four eye states

The eyes double as the status light. Four states, four colours, one meaning each:

| State | Eyes | File |
|---|---|---|
| **idle** | ember `#E07A3F` | `dunebot-state-idle.svg` |
| **thinking** | ember-hot `#F0904A` | `dunebot-state-thinking.svg` |
| **blocked** | `#C0392B` | `dunebot-state-blocked.svg` |
| **done** | pale sand `#E8C89A` | `dunebot-state-done.svg` |

`idle` is the resting state and the default anywhere no state is known. `thinking` is the only state
that may also move (the slow breath: ≤2 % of size over 4 s, one ease, nothing bounces). `blocked` is
an error state and nothing else — never a warning, never an inactive control. `done` is pale, not
grey: grey is the absence of state, pale is the end of one. Four states, not eight: the eight words a
bot prints in prose are copy, not eye colours.

## Where the assets are

| | |
|---|---|
| `brand/master-square.svg` · `master-rounded.svg` | 1024 masters, square and rounded |
| `brand/master-32.svg` · `mark-dune*.svg` | the small and flat cuts |
| `brand/icons/icon-*.png` + `Contents.json` | the 19 PNG sizes an app icon set needs |
| `brand/lockup-horizontal.svg` · `.png` | mark + wordmark |
| `brand/splash-1290x2796.png` | the launch splash |
| `brand/dunebot-state-{idle,thinking,blocked,done}.svg` | the four eye states |
| `brand/tokens.json` · `tokens.css` | palette, type, radius, motion, voice |
| `brand/sheet.html` | every asset on one page, for eyeballing a change |

The apps do not read `docs/` at build time. The two assets they compile are `DunebotLockup` and
`DunebotSplash` in `Apps/Shared/BrandAssets.xcassets`, which both targets reference; the app icon is
the `AppIcon` set built from `brand/icons/`. A change to the mark lands in `docs/brand/`, in that
catalog, and nowhere else.

## Do nots

- **No mouth.** Not a smile, not a line, not a chat bubble where a mouth would go.
- **No antenna.** No stem, no dot above the crest, no circuit trace, no ears, no handle.
- **No seventh colour.** The mark is night, sand, ember and cream. A new hue is a new brand; if a
  state needs a colour it takes one from `tokens.json` or it does not need a colour.
- **Never invert the eyes.** Not black on sand for print, not white on ember for a badge, not a
  knockout for a favicon. On a light background the body stays sand and the eyes stay ember.
- **No effects.** No drop shadow, no outer glow, no gradient added on top of the body's own, no
  outline, no glass overlay on the icon.
- **No second face.** Do not put the bot avatars' expressions, blinks or materials on the brand mark.
  The mark has exactly the four states above; a bot's face is a different, user-owned thing.

## The chrome is a theme; the mark is not

The product ships **eight palettes** — Midnight (the default), Graphite, Parchment, Gruvbox, Tokyo
Night, Catppuccin, Dracula and Nord — declared once, in `Sources/DuneUI/Theme.swift`
(`ThemeCatalog.all`), and worn by every window, page, bubble, card and control. They are the
well-known editor palettes people already read code in, mapped onto this app's own roles; a theme is
colour and nothing else, so radius, type and motion stay fixed.

The palette on this page — night, sand, ember, cream — is the **mark's**, not the chrome's. It is what
the artwork is painted with (the field the launch art is baked in, the body, the eyes) and it must not
move when a theme changes: no theme recolours the mark, and no brand colour reaches a button. The web
app wears the same eight, printed into `duned/assets/web/app.css` from the same Swift catalogue by
`Tools/release/web_tokens.py`, so the browser and the desktop cannot drift apart by a palette.

## Voice, in one paragraph

Short declaratives, one idea per sentence, no exclamation marks. A bot says what it did and what it
needs; it never narrates feelings. Errors name the failure and the single next step. The full rules
are in [`brand/brand.md`](brand/brand.md) under **Voice**.
