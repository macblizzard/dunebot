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
- Unknown `type` → `block 3 has no type this host draws (…list…)`.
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

## Atoms

`heading` {`text`} · `text` {`text`} (with `**bold**`) · `stat` {`label`, `value`, `unit`, `change`,
`change_unit`} · `divider` {} · `badge` {`text`, `tone` (`good`·`warn`)} · `link` {`text`, `url`} ·
`button` {`label`, `run` \| `url`} · `image` {`url`, `caption`} · `bar` {`label`, `value`, `max`,
`unit`}.

## Icons

`mail` `rupee` `bell` `cal` `check` `clock` `chart` `photo` `spark` `chat` `brain` `sun` `moon`
`sunset` `note` `globe` `search` `heart` `plane` `bed` `food` `walk` `pin` `trophy` `lock` `star`
`leaf` `flame` `ticket` `info` `alert`. An unknown name draws a dot; it is never a refusal.

## How a bot emits one

The bundled `agent-blocks` skill tells a bot when to reach for a block list rather than prose, and
how to write the card. The short form:

1. Write `cards/<id>.json` with `{"kind":"blocks","blocks":[…]}` in the bot's own home.
2. Put `::card{id="<id>" kind="blocks" file="cards/<id>.json"}` on its own line in the reply.
3. A tick list or a form is interactive; everything else is a drawing of facts the bot already has.

## What each surface must do

- **Mac and iPhone** (`Sources/DuneUI`, one implementation, both apps): every block type above,
  able to fall back to a readable text rendering for a type a build does not know — never a blank
  space, never a crash. `actions`/`tiles`/`form`/`checklist` are interactive where the surface can
  send a message; on a read-only surface they render as text.
- **Web page** (`duned/assets/web`, plain HTML/CSS/JS served by the host — no npm, no build step):
  the same names and fields, drawn with SVG/CSS. No `innerHTML` for any bot-supplied string.
- **Tests**: one guard per surface that every type in this document is handled, plus golden JSON in
  `fixtures/blocks/` that each surface's renderer is checked against.
