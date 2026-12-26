# `fixtures/blocks` — the documents both surfaces are checked against

`docs/BLOCKS.md` is the spec. These files are its worked examples: every surface that draws blocks —
the Mac and the iPhone (`Sources/DuneCards`, one renderer) and the web page (`duned/assets/web`) —
is checked against *these*, not against its own idea of the spec.

| file | what it is |
|---|---|
| `all-blocks.json` | one valid document with **all 37 block types** in it, plus every `chart` kind. A surface that draws this file draws the spec. |
| `unknown-block.json` | a document with a type no build knows (`hologram`) between two it does: the block must be drawn as a readable line, and the two around it must still draw. |
| `calculator.json` | one `calculator` block on its own — inputs, formulas, a chart whose x axis is a formula. |
| `simulate.json` | two `simulate` blocks: `dots` and `chart`. |
| `formulas.json` | the formula corpus: expressions, the scope they are evaluated in, and the number each must produce. |

Everything here is JSON a bot could have written: no surface reads a name from these files that the
spec does not define, and nothing here is allowed to be markup.

## `formulas.json`

`calculator` and `simulate` share one closed grammar (`docs/BLOCKS.md`), evaluated by each surface
rather than by the host. The corpus is the contract between the readings:

* `values` is the scope every case is evaluated in.
* `expect` is the number, within `tolerance` (money is `0.01`, arithmetic is `1e-9`).
* a case with `error` must be **refused**, and the refusal's diagnostic reason must contain that word —
  an unknown function is refused by name, never evaluated as zero. Native cards keep the diagnostic
  separate from the natural-language sentence shown to their reader.

### The financial helpers, defined

The spec names the helpers and their arguments but not their arithmetic; the corpus pins it, so the
two readings cannot drift. `rate` is always **per cent a year**, and `years`/`after` are years.

| call | what it is |
|---|---|
| `emi(p, rate, years)` | the monthly payment on `p`: `n = years*12`, `i = rate/100/12`; `p*i*(1+i)^n / ((1+i)^n - 1)`; `p/n` when `rate` is 0. |
| `sip(monthly, rate, years)` | the value of `monthly` paid at the **start** of each month: `monthly*((1+i)^n - 1)/i*(1+i)`; `monthly*n` when `rate` is 0. |
| `sip_value(monthly, rate, after)` | the same arithmetic under the spec's other argument name. |
| `pct(part, whole)` | `part/whole*100`; `0` when `whole` is 0 (a percentage of nothing is 0, not an infinity). |
| `balance(p, rate, years, after)` | what is still owed after `after` years: `p*(1+i)^k - emi*((1+i)^k - 1)/i`, `k = after*12`; `max(0, …)`. |
| `principal_paid(p, rate, years, after)` | `p - balance(…)`. |
| `interest_paid(p, rate, years, after)` | `emi*k - principal_paid(…)`: what went out, less what came off. |
| `prepay_years(p, rate, years, extra)` | years saved by paying `extra` at the end of every year: the loan is walked month by month (a closed form does not survive the extra payment), and `(years*12 - months)/12` is the answer. |
| `prepay_interest(…)` | the interest saved by the same walk, against the walk with no extra. |

`round(x)` rounds half **away from zero** (`round(2.5) == 3`, `round(-2.5) == -3`), which is what
`Double.rounded()` does in Swift and what a reader expects on paper. `round(x, n)` rounds to `n`
places. `^` is right-associative and binds tighter than `*`; comparisons yield `1` or `0` so `if`
can take them; `/` by zero is refused rather than drawn as a number that is not true.
