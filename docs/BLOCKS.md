# Blocks — structured answers, drawn

A **block** is one piece of an answer that reads better drawn than written: a chart, a comparison,
a checklist, a calculator. A bot emits a list of blocks instead of prose; each surface (Mac, iPhone,
web page at `/app`) draws them with its own native widgets.

Blocks travel as a **card** of kind `blocks`, so they use the same delivery Dunebot already has: the
bot writes a card file, the transcript carries `::card{id="…" kind="blocks" file="cards/….json"}`, and
every surface resolves it through `GET /v1/cards/{id}` (`duned/src/cards.rs`). Nothing new is fetched
and nothing is rendered from a string a page could inject — a card is JSON, validated by the host.

## The document

```json
{
  "kind": "blocks",
  "blocks": [ { "type": "chart", … }, { "type": "callout", … } ]
}
```

Rules the host enforces (`validate_blocks`), each refusal a sentence:

- `blocks` is an array of 1–60 objects, each with a `type` from the table below.
- Unknown `type` → `block 3 has type "chartt", which this host does not draw (…list…)` — the kind
  the bot wrote is named first, then the kinds it may use.
- Numbers must be finite JSON numbers; a value that is a string where a number belongs is refused.
- Any text field is capped (titles 200, labels 60, body text 2 000 characters); a longer one is
  refused by name, never silently truncated.
- No block may carry HTML or a script; every surface renders text as text.

Numbers are **only** what the bot was given by a tool or the user — a block never invents data.

## Containers

| type | fields | notes |
|---|---|---|
| `section` | `title`, `collapsed` (bool), `children` ≤30 | a titled card; `collapsed` folds it |
| `row` | `children` 2–3 small blocks | side by side when wide, stacked when narrow |
| `grid` | `children` 2–6 small blocks | two columns |
| `columns` | `children` 2–3 big blocks | stacked in narrow layouts |
| `tabs` | `tabs` [{`label` ≤30, `children`}] 2–6 | top level only |
| `include` | `id` | embeds a tool board by its id |

## Data blocks

| type | fields |
|---|---|
| `chart` | `kind` (`line`·`bar`·`hbar`·`donut`·`pie`·`stacked`·`area`·`combo`), `title`, `x` [labels], `series` [{`name`, `data` [numbers \| null]}], `unit`, `tone` (`change`), `source` |
| `kpis` | `items` 2–4 [{`label`, `value`, `unit`, `change`, `change_unit` (`%`·`pt`), `trend` [numbers]}] |
| `table` | `columns` ≤8, `rows` ≤30 (a cell per column), `caption`, `highlight` {`row`} \| {`column`} |
| `list` | `title`, `ranked` (bool), `items` ≤12 [{`title`, `subtitle`, `value`, `icon`, `image`, `run`, `url`}] |
| `heatmap` | `title`, `rows` ≤12, `cols` ≤12, `values` (one list per row), `unit`, `scale` (`diverging`·`sequential`) |
| `progress` | `title`, `value`, `goal` > 0, `unit`, `steps` ≤6 [{`label`, `at`}] |
| `streak` | `count`, `label`, `unit`, `days` ≤7 [{`label`, `date`, `done`, `today`}] |
| `timeline` | `title`, `groups` ≤14 [{`label`, `items` ≤12 [{`time`, `title`, `place`, `note`, `icon`}]}] |
| `flow` | `id`, `title`, `direction` (`right`·`down`), `nodes` 2–10 [{`id`, `label`, `icon`, `note`, `holds`}], `groups` ≤3 [{`label`, `nodes`, `count`}] |
| `steps` | `title`, `for` (a flow id), `items` 2–12 [{`title`, `text`, `node`, `image`, `holds`, `send`, `tick`}] |
| `layers` | `title`, `caption`, `layers` 2–12 [{`id`, `label`, `tone`, `note`}] |
| `flip` | `title`, `cards` 2–12 [{`front` ≤120, `back` ≤240, `image`}] |
| `checklist` | `title`, `numbered` (bool), `items` ≤40 (string, or {`text`, `group`}) |
| `form` | `id`, `title`, `fields` ≤12 [{`id`, `kind` (`select`·`radio`·`checkbox`·`slider`·`text`), `label`, `value`, `required`, `group`, `options`, `min`, `max`, `step`, `unit`, `placeholder`, `multiline`}] |
| `calculator` | `inputs` ≤6 [{`id`, `label`, `min`, `max`, `step`, `value`, `unit`}], `outputs` ≤6 [{`label`, `formula`, `unit`}], `chart` |
| `simulate` | `title`, `t` {`name`, `to`, `step`, `unit`, `speed`}, `inputs` ≤4, `values` {name: number}, `view` {`kind` (`dots`·`chart`), `per`, `start`, `piles` 1–3}, `unit`, `source` |

`calculator` and `simulate` formulas are evaluated by the surface from a closed grammar — numbers,
ids, `+ - * / ^ ( ) < > ==`, `min`, `max`, `round(x, n)`, `abs`, `if(c, a, b)`, and the financial
helpers `emi(p, rate%, years)`, `sip(monthly, rate%, years)`, `pct(part, whole)`,
`prepay_years(p, rate%, years, extra)`, `prepay_interest(…)`, `balance(p, rate%, years, after)`,
`principal_paid(…)`, `interest_paid(…)`, `sip_value(monthly, rate%, after)`. No other calls exist;
an unknown function is refused by name.

## Blocks that speak, and blocks that act

| type | fields | behaviour |
|---|---|---|
| `callout` | `tone` (`info`·`tip`·`warn`), `title`, `text` | one per answer is a rule of thumb, not a limit |
| `actions` | `items` ≤3 [{`label`, `run`}] | each sends its `run` as a message |
| `tiles` | `items` 2–8 [{`title`, `subtitle`, `image`, `icon`, `ask`, `run`}] | `ask` fills the composer, `run` sends |
| `images` | `title`, `images` 1–12 [{`url` (https), `caption`, `source`}] | real photos only |
| `source` | `text`, `url` (https) | the last line of an answer |
| `file` | `name`, `url` (the signed link, http or https), `size` (bytes), `mime`, `title` | a file the host holds — never an invented link |

## Atoms

`heading` {`text`} · `text` {`text`} (with `**bold**`) · `stat` {`label`, `value`, `unit`, `change`,
`change_unit`} · `divider` {} · `badge` {`text`, `tone` (`good`·`warn`)} · `link` {`text`, `url`} ·
`button` {`label`, `run` \| `url`} · `image` {`url`, `caption`} · `bar` {`label`, `value`, `max`,
`unit`}.

## Icons

`mail` `rupee` `bell` `cal` `check` `clock` `chart` `photo` `spark` `chat` `brain` `sun` `moon`
`sunset` `note` `globe` `search` `heart` `plane` `bed` `food` `walk` `pin` `trophy` `lock` `star`
`leaf` `flame` `ticket` `info` `alert`. An unknown name draws a dot; it is never a refusal.

## The catalogue, the pre-check and the recipes

The document above is prose for a person. The same list ships as **data**, so a bot can read what
this build actually draws instead of inferring it:

| route | what it answers |
|---|---|
| `GET /v1/blocks/catalog` | one entry per kind: `kind`, `for`, `use_when`, `fields`, `requires`, `example` |
| `POST /v1/blocks/validate` | `{"ok": true, "problems": []}` or the problems, each `{path, kind, field, message}` |
| `GET /v1/blocks/recipes` | the layouts that ship, each `{name, for}` |
| `GET /v1/blocks/recipes/{name}` | one recipe: `{name, for, blocks}` |

The catalogue lives in `duned/assets/blocks/catalog.json` and is embedded in the binary. It is
**held to the renderers**: its kinds must be exactly the ones `BlocksModel.swift` decodes and the
host's `BLOCK_TYPES` lists, and every `example` must pass the validator a bot's card passes
(`duned/src/blocks_check.rs` runs that in `cargo test`). A catalogue that teaches a block the host
refuses is worse than no catalogue.

The pre-check is the **same function** the save path runs — `cards::validate_blocks` delegates to
`blocks_check::validate_card` — so a document that answers `ok: true` is one the card route will
read. `path` walks the document (`1.children[0].title`), `kind` is the block type, `field` is the
field, and `message` is the sentence the save path would refuse with.

The recipes (`duned/assets/blocks/recipes/*.json`) are **starting points**: a full `blocks` array
for a monthly report, a dashboard, a tracker, a checklist-and-progress plan, a comparison table and
a timeline itinerary, each one validating clean. The `agent-blocks` skill says which to reach for
and that the figures in them are placeholders.

## How a bot emits one

The bundled `agent-blocks` skill tells a bot when to reach for a block list rather than prose, and
how to write the card. The short form:

1. Write `cards/<id>.json` with `{"kind":"blocks","blocks":[…]}` in the bot's own home.
2. Put `::card{id="<id>" kind="blocks" file="cards/<id>.json"}` on its own line in the reply.
3. A tick list or a form is interactive; everything else is a drawing of facts the bot already has.

## Decisions the implementation forced

This document was written first and three renderers and one validator were built against it. Where
it was silent, the implementation had to decide; those decisions are here, and each says why, so the
next surface can follow them rather than invent a fourth reading.

- **The block index is zero-based.** `block 3 has no type …` is the *fourth* block. The document says
  "by index", and the validator already spoke that way for the other kinds (`facts[2].value`), so the
  same number means the same position everywhere a bot reads a refusal.
- **The sentence form is `<block> <field> <rule>`.** `block 2 children[0] title is 240 characters; the
  most it may be is 200` — path first, rule second, no backticks, no JSON dump. A nested refusal
  carries the path that reached it (`children[0]`, `tabs[1].children[0]`) because "a title is too long"
  does not tell a bot which of eleven titles to shorten.
- **A `blocks` refusal is its own kind of refusal.** `CardError::BadBlock` rather than the infographic's
  `BadField`, whose `detail` is prefixed `infographic card:` for a reason that does not apply to a
  sentence that already names its block.
- **`https:` is the only scheme, for every URL a block names.** The page's CSP is
  `img-src 'self' https:` — a picture a block names is fetched by the reader's browser, so a block
  may not name `http:`, `data:`, `javascript:` or a blob, and a surface needs no second gate.
- **Text may not look like markup.** A field is refused when it carries `<script`, `<style`,
  `javascript:`, or a `<` that opens a tag (`<b`, `</`, `<!`, `<?`). `5 < 6` and `a < b` stay legal:
  an angle bracket that opens no tag is arithmetic, and refusing it would fail ordinary prose.
- **The caps the tables omit are stated here now.** A chart holds at most 8 series and 60 points each
  (the document caps neither, and an unbounded list is an unbounded page); containers nest at most 6
  deep (a page, not a card — and the recursion has to be bounded somewhere); `section.children` may be
  empty but a `row`/`grid`/`columns`/`tabs` may not (it needs 2, 2, 2, 1 children respectively);
  `calculator` needs 1–6 outputs, `simulate` 1–3 piles.
- **Required fields are the ones a block is meaningless without.** `heading.text`, `text.text`,
  `callout.text`, `source.text`, `badge.text`, `link.{text,url}`, `image.url`, `stat.{label,value}`,
  `bar.{label,value}`, `chart.{kind,series}`, `table.{columns,rows}`, `kpis.items`, `progress.{value,goal}`,
  `streak.count`, `form.{fields}`, `calculator.outputs`, `simulate.{t,view}`, `tabs.tabs`,
  `include.id`, `actions.items`, `tiles.items`, `images.images`, `flip.cards`, `layers.layers`,
  `flow.nodes`, `steps.items`, `timeline.groups`, `checklist.items`, `heatmap.{rows,cols,values}`.
  Everything else is optional, and a `button` must carry `run` or `url` because one that carries
  neither does nothing when pressed.
- **`holds` has two shapes.** On a `flow` node it is a list of chips (`"Tokens"`, `{"text": "cat",
  "tone": "accent"}`). On a `steps` item it is `{"<node id>": [chips]}` — the step says which node it
  lights — because that is the shape the worked examples in this family use and both read as "what is
  in this node". The validator accepts either on either block.
- **The formula conventions, spelled out.** A rate is a percent **per year**; `emi`, `balance`,
  `principal_paid`, `interest_paid` and `sip_value` compound **monthly** (`rate / 1200`, `years * 12`);
  `emi(p, rate%, years)` is the standard annuity payment; `sip(monthly, rate%, years)` is a monthly
  contribution's future value, paid at the start of each month; `prepay_years` and `prepay_interest`
  pay the EMI plus `extra` every month and report the time saved and the interest saved; `pct` is
  `part / whole * 100`. Division by zero is `0`, not `Infinity`. The host validates the grammar and the
  arity; the surface evaluates. A name that is not a function is a bare input id, so an unknown
  *function* is refused by name and an unknown *id* draws a sentence in place of the output.
- **The page fetches the card by bot, not by session.** The apps call
  `GET /v1/cards/{id}?session=…` because a device holds the session id; a browser holds a cookie and a
  bot name, so the page calls `GET /app/bots/{bot}/cards/{id}`, which runs the *same* `read_card`
  guards and answers the same `{card, mtime, final}` body. Two routes, one validator and one
  sentence per refusal — never a second schema. That route is a row in `docs/FEATURE_MATRIX.md`.
- **`include` on the web is a sentence, not an embed.** The apps draw a tool board natively; the page
  has no board host (`/app` is server-rendered HTML), so the block draws the board's id and says the
  page does not draw boards. A block that drew nothing would be worse.
- **`pie` and `donut` draw the first series; `combo` draws the first as bars and the rest as lines.**
  A pie of six series is not a pie. The legend names every series either way.
- **`chart.x` labels are optional and a `null` point is a gap.** A missing point breaks the line rather
  than dropping it to zero — a zero the tool never reported is an invented number.
- **A card is a content column, not a panel that fills the window.** The transcript around it is
  960 pt wide because that is right for prose; a chart, a table or three numbers at 960 pt reads as
  stretched. So a card is capped at **720 pt** on the Mac and the iPhone and **46 rem** on the page,
  and it is *left*-aligned on the message's own edge — centred would detach it from the bot's text.
  A narrower window still gets the whole width, so a phone card stays edge to edge. Height is never
  fixed: a card is as tall as its blocks. Inside that column a table scrolls sideways rather than
  widening the card, a picture keeps its own aspect and is never blown up past its natural size, and
  the small atoms (kpi cells, badges, buttons) wrap rather than stretch one item across the column.
  **Every card kind shares the column, not just this one**: a tool call, an approval, a task, a draft
  email, an infographic, a gen-UI board and an A2UI surface all draw in it, because the number lives
  in `CardMeasure.column` (DuneKit) and each transcript applies `View.cardColumn()` where it draws a
  card. A renderer that sets a width of its own is the bug this rule replaced: the first fix capped
  this card alone, and every other kind stayed at the window's width.

## What each surface must do

- **Mac and iPhone** (`Sources/DuneUI`, one implementation, both apps): every block type above,
  able to fall back to a readable text rendering for a type a build does not know — never a blank
  space, never a crash. `actions`/`tiles`/`form`/`checklist` are interactive where the surface can
  send a message; on a read-only surface they render as text.
- **Web page** (`duned/assets/web`, plain HTML/CSS/JS served by the host — no npm, no build step):
  the same names and fields, drawn with SVG/CSS. No `innerHTML` for any bot-supplied string.
- **Tests**: one guard per surface that every type in this document is handled, plus golden JSON in
  `fixtures/blocks/` that each surface's renderer is checked against.
