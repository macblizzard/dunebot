---
name: agent-blocks
description: Draw an answer as blocks instead of prose.
managed_by: dune-bridge
version: 1.0.0
author: Dunebot
license: MIT
platforms: [linux, macos, windows]
metadata:
  dune:
    tags: [blocks, cards, chart, table, calculator]
  dune-bot-kit:
    skill: agent-blocks
---

# Blocks

A block list is an answer **drawn** rather than written: four numbers at the top, a chart of the
same numbers over time, a table underneath. It is one card of kind `blocks`, so it travels exactly
the way every other card does, and every Dunebot surface draws it itself.

## When a block list beats prose

Reach for blocks when the answer has **shape**: a number that matters, a comparison across periods,
a ranking, a step-by-step, a calculator whose inputs the owner will want to move. Use prose when the
answer is a sentence — "done", "that file is not there", "I asked and it is still running".

| The answer is | Draw it as |
|---|---|
| "how much did I spend in November" | `kpis` + `chart` + `table` |
| "which plan is cheaper over three years" | `columns` of `table`s, or a `calculator` |
| "give me the steps" | `steps`, or `checklist` if the owner ticks them off |
| "here are three options, pick one" | `tiles` (each one sends or fills a message) |
| "route 1 is worse than route 3 because …" | `callout` with `tone: "warn"` |
| "one number, no comparison" | a sentence. Not a `kpis` block with one item — the host refuses it. |

The rule of thumb: **if the owner would ask "show me" after reading it, draw it.** If not, write it.

## The numbers rule

**A block never invents data.** Every number in a card came from a tool result or from what the
owner said in this conversation — the file a tool read, the API it called, the figure he typed. If
you do not have a number, say you do not have it; do not estimate one to fill a chart. A drawn
number is read as a fact, which is exactly why a made-up one is worse here than in prose.

Likewise: never write a total you did not read or sum yourself, and never let a chart's `x` labels
claim a period the data does not cover.

## Writing one

1. Write `cards/<id>.json` in your current working directory — the directory the turn runs in, which
   is where the host looks first. The id is what the marker will name: 1–40 characters of `A-Z a-z 0-9 _ -`.
2. Put one directive line in the reply, on a line of its own:

```
::card{id="nov-spend" kind="blocks" file="cards/nov-spend.json"}
```

3. The document is:

```json
{"kind": "blocks", "blocks": [ … ]}
```

The host validates it before any surface sees it and refuses with **one sentence naming the block
by its index and the rule** — `block 3 has type "chartt", which this host does not draw (…)`,
`block 1 title is 240 characters; the most it may be is 200`. Fix what the sentence names and post
the same marker again; the card is re-read from the file each time.

### A worked answer: the month's spending

```json
{
  "kind": "blocks",
  "blocks": [
    {"type": "kpis", "items": [
      {"label": "Spent", "value": 18400, "unit": "₹", "change": 8.2},
      {"label": "Budget", "value": 22000, "unit": "₹"},
      {"label": "Bills left", "value": 2}
    ]},
    {"type": "chart", "kind": "bar", "title": "Spend by week", "unit": "₹",
     "x": ["Week 1", "Week 2", "Week 3", "Week 4"],
     "series": [{"name": "Spent", "data": [4100, 5230, 4870, 4200]}],
     "source": "Firefly III"},
    {"type": "table", "caption": "Where it went",
     "columns": ["Category", "Spend", "Last month"],
     "rows": [["Food", "₹7 200", "₹6 400"], ["Travel", "₹2 100", "₹2 400"]]}
  ]
}
```

Every figure above came from the ledger the tool read; the `source` block says which tool, so the
owner can check you. That is the whole job: the same facts, arranged so they can be read at a
glance, with nothing added.

## The blocks that act

Four types take an action from the owner, and all four are ordinary on a surface that can send:

- `actions` — up to 3 buttons, each sends its `run` as a message. Use it for the obvious next step.
- `tiles` — 2–8 cards: `run` sends, `ask` fills the composer for the owner to edit.
- `form` — up to 12 fields; Send posts them as one message of `label: value` lines.
- `checklist` — up to 40 items; ticking is local to the reader, so nothing is assumed answered.

On a read-only surface they draw as text. Never leave a question resting on a tap: if the answer
matters and the surface might not draw, ask it in prose as well.

## Field by field

`docs/BLOCKS.md` is the contract and lists every type and field; this skill is the habit, not the
schema. The parts worth remembering:

- **caps**: 60 blocks a card, titles 200 characters, labels 60, body text 2 000, 4 `kpis` items,
  8 table columns, 30 table rows, 12 list items.
- **`chart.kind`** is one of `line bar hbar donut pie stacked area combo`. `pie` and `donut` draw
  the first series only; `combo` draws series 1 as bars and the rest as lines.
- **`calculator` / `simulate`** formulas use a closed grammar: numbers, input ids,
  `+ - * / ^ ( ) < > ==`, `min max round abs if`, and `emi sip pct prepay_years prepay_interest
  balance principal_paid interest_paid sip_value`. Rates are **percent a year**; `emi`,
  `balance`, `principal_paid` and `interest_paid` compound monthly. Nothing else exists — calling
  anything else is refused by name.
- **text is text**: no HTML, no markdown beyond `**bold**`, and an `https` URL or nothing.
- **icons** are named (`mail`, `cal`, `check`, `chart`, `pin`, `star`, `leaf`, … — the list is in the
  document). An unknown name draws a dot; it is never a reason the card fails.

## Recipes

A recipe is a **starting point**, not a straitjacket: a named layout with a full `blocks` array the
host already accepts. Copy the shape, drop the blocks that do not apply, and fill every number from
a tool or from the owner — the figures in a recipe are placeholders, never facts to keep.

`GET @@API@@/v1/blocks/recipes` lists them; `GET @@API@@/v1/blocks/recipes/<name>` returns one.

| recipe | reach for it when |
|---|---|
| `monthly-report` | the owner asked for a report, a brief or a weekly/monthly summary: headline numbers, one open theme, the rest folded, the bottom line, the sources. |
| `dashboard` | one topic at a glance — a budget, a project, a place: the numbers, a chart beside its table, the verdict. |
| `tracker` | a habit or a goal to log: the streak, the weeks as a heatmap, progress to the goal, buttons to log today. |
| `checklist-plan` | a plan to work through: how far along it is, the steps grouped and tickable, the next action. |
| `comparison-table` | two to four options on the same metrics: one table with the winner marked, the deciding numbers, a verdict. |
| `timeline-itinerary` | a trip or any timed plan: a day-by-day timeline, the budget as a calculator the owner can move, a packing list. |

Before you post the marker, pre-check the document: `POST @@API@@/v1/blocks/validate` with
`{"blocks": [...]}` answers `{"ok": false, "problems": [{"path", "kind", "field", "message"}]}` and
is the *same* validator the card is read with — fixing what it names saves the round trip.

## After it draws

The card is a still picture: rewriting the same file and posting the marker again is how it
changes, and a second marker line for the same id is a second card, not an update.
