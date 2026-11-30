# The web app

`duned` serves a browser app at **`/app`** on the same listener, same origin and same port as `/v1`.
It is the same product in a browser: the roster, a conversation you can send into and watch stream,
the tool calls and reasoning a turn produces, the two things that pause a bot (an approval and a
request for a credential or a choice), attachments, bot management, the host's provider logins, and
a settings page for the session this tab is using.

Nothing extra is installed for it. There is no second service, no static-site container and no
reverse-proxy rule: the daemon that already answers the apps answers the browser.

```
open http://<host>:8788/app
```

## Why it is built this way

**Decision: server-rendered Rust (maud) + a hand-written script + SSE. No WASM, no bundler, no npm.**

The runtime image must contain no Python and no Node (`docs/RUST-FIRST.md`). That leaves two honest
routes, and the cost of each is different in kind:

| | server-rendered (chosen) | WASM SPA (Leptos/Yew + trunk) |
|---|---|---|
| build | `cargo build` only | `trunk` + `wasm-bindgen` + a second `cargo build` for `wasm32-unknown-unknown`, pinned in the Dockerfile |
| image | one binary, a few hundred KB more | ~1.5–4 MB of wasm + JS glue in the binary, and the toolchain in the build image |
| offline | works: every byte comes from this daemon | works, after the first load, if a service worker is added |
| testability | the HTML is a Rust function: assert on it with a normal test | UI logic is wasm: needs a browser harness (`wasm-bindgen-test`, headless Chrome) in CI |
| failure modes | none new: the same binary that already serves `/v1` | version skew between `.wasm`, glue and HTML; hydration mismatches |
| streaming | SSE from the process that runs the turn | the same SSE, plus a client-side state machine |

Server-rendered won because every axis that matters here — build, image, testability, failure modes —
is cheaper, and the only thing a SPA buys (rich client state across navigation) is not needed to send
a message and watch an answer. Maud is a proc-macro: `html! { … }` compiles to Rust that writes bytes.
There is no template file to read at run time and no template engine in the image.

The script is plain JavaScript (one `EventSource`, a few `fetch` calls, one textarea), embedded as a
Rust string in `duned/src/web/assets.rs`. It is deliberately not a `.js` file in the tree:
`Tests/test_rust_first.py` treats every `.js` file as an interpreter shipped on the runtime path, and
the answer to that is not to widen the allowlist but to stop pretending browser code is container code.

Nothing served references another host. That is both a rule and a test —
`web::assets::tests::nothing_served_reaches_another_host` and, on the served pages,
`web::tests::every_page_renders_for_a_signed_in_browser_and_reaches_no_other_host` plus
`every_page_has_one_stylesheet_one_script_and_no_inline_script`. The CSP the daemon sends says the
same thing to the browser:

```
default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self';
connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'
```

## The web app mirrors the desktop layout by construction

The browser app is not a lookalike; it is the same layout with the same values, and the values live in
one place each.

**Where the shared values live**

| what | the desktop's declaration | the web's declaration |
|---|---|---|
| palette | `docs/brand/tokens.css`, mirrored by `Sources/DuneUI/Theme.swift` | the `--db-*` block at the top of `duned/assets/web/app.css` |
| radii | `Tokens.radiusGrouped/Card/Control/Small/Bubble/Composer/Picker` (`Sources/DuneUI/Tokens.swift`) | `--r-grouped/--r-card/--r-control/--r-small/--r-bubble/--r-composer/--r-picker` |
| type scale | `Tokens.textSM/MD/LG/XL`, `chatBodyMacOS`/`chatLineMacOS`, `rosterName`, `rosterMeta`, `chatHeaderTitle` | `--t-sm/--t-md/--t-lg/--t-xl/--t-chat/--t-chatline/--t-roster/--t-meta/--t-header` |
| geometry | `Geometry` — sidebar, roster row, search field, chat header, reading column, composer | `--sidebar`, `--roster-row`, `--search-h`, `--head`, `--measure`/`--inset`, `--composer-h`/`--ctl` |
| motion | `docs/brand/brand.md` §Motion | `--ease`, `--dur`, `--quick` |

The numbers are pinned twice, on purpose: `web::tests::the_stylesheet_carries_the_desktops_own_token_values`
asserts each one against the value the desktop declares, and
`Tests/test_web_app_surface.py` asserts the same table from the CSS alone. A change to one side fails
a test on the other until both are moved together.

**Secondary text is a contrast target, not a taste.** `web::tests::secondary_text_clears_five_point_three_to_one_on_both_surfaces`
computes WCAG ratios from the hexes the stylesheet actually ships and fails under 5.3:1 on both the
canvas and the sidebar surface. `--db-soft` (cream at 72 %, flattened) is the scan-in-passing tier and
`--text-muted` (cream at 62 %) the caption tier; the palette's `sandDeep` stays the quiet mark on the
canvas because it measures 5.15:1 on the sidebar surface.

**The rule: a new desktop component ships with its web equivalent, in the same change.** If the
component is interactive, the web version must work with JavaScript off (a form, a link, a `<details>`
or a server-rendered state) and the script may only add to it. If the component cannot exist in a
browser, the parity table below gets a row saying so and naming the substitute — a capability with no
row is the one kind of gap this app does not allow.

## Shape

* `/` redirects to `/app`; `/app` to `/app/bots`, or to the login page when there is no session.
* A **session** is a cookie this process minted after the owner proved they hold a pairing secret.
  The secret is the code `duned pair` printed (redeemed through the same `pairing` store the apps
  use), the host's local token, or an already-paired device's `device_id` + refresh token. No new
  credential type exists: what is new is only that a browser may hold the result in a cookie.
* Every state-changing form carries the session's CSRF token and is refused without it.
* A turn runs in this process (`harness::run_turn_with`) and streams to the page over SSE. A
  permission request becomes a real form; the turn waits for the answer.
* The shell is two panes — a sidebar (roster, search, sections, floor) and a pane (header, transcript,
  composer) — and collapses to one pane under 720 px, with a back control in the conversation's
  header. Nothing but the transcript scrolls.

## Signing in

Three ways in, all of them credentials that already existed:

1. **A pairing code.** Run `duned pair` on the host and type the six digits at `/app/login`. The code
   is redeemed through the same `pairing` store `POST /v1/pair/claim` uses, and the browser becomes a
   real device (`name: Web`, `platform: web`) in `/v1/devices`, so it can be revoked like any other.
2. **A link with the code in it.** `http://<host>:8788/app?code=123456` signs in and redirects to the
   bot list. `?token=` is accepted as an alias.
3. **An already-paired device.** The device id and refresh token from the app's pairing response, on
   the login page.

The host's own local token (`<state>/local.token`) is also accepted, for the same reason on-host
scripts can call `/v1`: it is a service-owned principal no device can impersonate.

What the browser keeps afterwards is a session cookie, `dune_web`: `HttpOnly`, `SameSite=Strict`,
`Path=/`, seven days. The session lives in the daemon's memory, so a restart signs everyone out.

**No conversation is readable without a session.** Every page is behind it; the only anonymous routes
are `/app/login` and `/app/assets/*`.

**CSRF.** Every state-changing form carries the session's own token in `_csrf` and is refused with
`403` without it: send, upload, approve, answer a card, title, reset, compact, cancel, edit a bot,
create a bot, delete a bot, a provider login, sign out. The comparison is constant-time.

## Routes

| surface | route | state |
|---|---|---|
| roster | `GET /app/bots` | every `bots/<id>` and every engine `profiles/<id>`; harness and model; a new-bot form; edit and delete per row |
| conversation | `GET /app/bots/{bot}` | newest 40 messages, `?before=<seq>` for older pages |
| send | `POST /app/bots/{bot}/send` | starts one harness turn; **queues** the message when a turn is running |
| stream | `GET /app/bots/{bot}/events/{turn}` | SSE; whole turn replayed from `n=1`, then live |
| stop | `POST /app/bots/{bot}/cancel` | sets the turn's `CancelFlag`; the agent gets its own `session/cancel` |
| title | `POST /app/bots/{bot}/title` | the roster's second line and the header's name |
| reset | `POST /app/bots/{bot}/reset` | archives the conversation, starts an empty one |
| compress | `POST /app/bots/{bot}/compact` | folds all but the newest 8 rows into the archive |
| archive | `GET /app/bots/{bot}/archive` | the histories a reset or a compaction moved aside, `?id=` for one |
| edit a bot | `GET`/`POST /app/bots/{bot}/edit` | through `bot_admin::edit`, the same implementation `PATCH /v1/bots/{bot}` calls |
| approvals | `GET`/`POST /app/bots/{bot}/approvals/{key}` | an owner request from the turn's `OwnerHub`, as a real form; the turn waits |
| attachments | `GET`/`POST /app/bots/{bot}/attachments` | 25 MB cap, stored on disk, listed, drawn inline when an image, downloadable |
| requests | `GET /app/cards` | credential cards, masked fields, `store` writes to the vault; clarify options |
| providers | `GET`/`POST /app/providers`, `POST /app/providers/delete` | one harness login per driver, listed as a mask, added for any slug (including `opencode-go`), removed |
| settings | `GET /app/settings` | providers, connection, appearance, notifications, sign out |
| search | `GET /app/search?q=` | bot names and the words in their conversations |
| unread | `GET /app/unread` | the roster's counts as JSON, for a tab that comes back |
| assets | `GET /app/assets/{file}` | CSS, JS, brand mark — embedded in the binary |

A turn is `harness::run_turn_with` — the same code `duned harness run` uses — with the shared owner
store (`harness::owner::OwnerHub`) as its `Approver`, so a permission request and an `ask_owner` call
are the same request, answered the same way. One turn per bot: a second send while one is running is
queued, and the page says so above the composer.

The conversation is stored at `$DUNE_HOME/web/conversations/<bot>.jsonl`, one row per line, with
`<bot>.meta.json` beside it for the title, the read marker and the compaction point; archived
histories go to `web/conversations/archive/`, and the shelf to `$DUNE_HOME/web/attachments/<bot>/`.
All plain files: readable with `tail`, no schema migration, nothing to vacuum.

## Capability parity

One row per capability. **yes** — the browser does it, the same way the app does. **substitute** — the
browser cannot do it as written; this is what shipped instead. **impossible** — the browser has no
route to it at all, and the substitute column says what a person sees instead. No row is blank.

| capability | status | what the web app does |
|---|---|---|
| two-pane layout, collapse to one | yes | sidebar + pane; under 720 px one pane with a back control in the header |
| bot rows: face, name, preview, time, unread | yes | the same four facts, drawn from the transcript's own files |
| transcript: user / bot bubbles | yes | 20 px radius and sand tint for the owner, 16 px and surface for the bot; timestamps under |
| streaming deltas | yes | SSE → the stream bubble; text only |
| tool cards | yes | one folded card per call, status dot, output folded past 12 lines |
| folded reasoning row | yes | a `<details>` with the reasoning behind it, dim and recessed |
| approvals, answer and deny | yes | the host's options as buttons, the refusing one quiet; a typed secure-entry field |
| secure entry (secret, sudo, code) | yes | a password field, posted once, never echoed |
| attachments: upload, view, download | yes | the shelf; images drawn inline in the transcript, files as chips |
| message timestamps | yes | `<time>` in UTC, rewritten to the reader's zone by the script; hover brightens |
| create / edit / delete a bot | yes | the roster's forms and `bot_admin`, the API's own implementation |
| providers: list, add any slug, delete | yes | masked list; a text field takes any provider id the CLI accepts |
| conversation title | yes | stored per bot, shown in the header and the row |
| reset (history archived) | yes | archives the file, starts a new conversation |
| archive list | yes | per bot, with counts, and a readable copy of each |
| compress context | substitute | the turn path carries no context between sends, so a compaction folds the *visible* history into the archive and keeps the newest 8 rows; it does not shrink a model window that was never filled |
| cancel a running turn | yes | `POST /cancel` sets the harness's own `CancelFlag`; Escape does the same |
| mid-turn steering | substitute | the harness turn route has no steer verb, so a message sent mid-turn is **queued** (4 deep) and starts when the turn ends; the page shows the queue above the composer |
| settings: providers, connection, notifications, sign out | yes | `GET /app/settings` |
| settings: appearance / theme | substitute | the palette is the product and is fixed; the page says so, and Reduce Motion is honoured |
| unread badges | yes | counted from the last open; refreshed on focus by `/app/unread` |
| bot search | yes | `GET /app/search` over names and message text |
| keyboard: send, newline, cancel, focus search | yes | Enter sends, Shift+Enter breaks the line, ⌘/Ctrl+Enter sends, Escape stops, `/` focuses search |
| desktop notifications | substitute | no Web Push subscription exists on this host; the roster's dot and the tab title are the notification, and the settings page asks for the browser's own permission for an in-tab banner |
| push while the tab is closed | impossible | nothing is delivered to a closed tab; the unread dot is what a return shows |
| voice capture / dictation | impossible | the audio control is drawn and disabled: transcription needs a paired device's ticket, and a cookie session does not mint one. Use the desktop or mobile app |
| read-aloud / voice conversation | impossible | the same pairing, and no microphone lifecycle a page can own |
| local computer control, display take-over | impossible | `/v1/display/*` is device-issued; a browser session is not a display client. The apps are the way in |
| Live Activities, Dynamic Island, menu-bar extras | impossible | no OS surface for a page; the tab title carries the count instead |
| pets | impossible | a pet is a macOS panel and an iOS widget; the roster's live dot is all a browser sees |

### Against the feature map

`docs/PARITY.md` carries one row per surface under **Web app** (`web-*`), each with a status, so this
table and the map cannot drift apart.

## Testing

* `duned/src/web/tests.rs` — one test per page and per control, the auth refusals, the CSRF refusals
  on every state-changing form, an upload, a stored credential answer, a clarify answer, paging, the
  token/contrast proofs, the two-pane shell, the roster row's four facts, the composer's four
  affordances, the transcript's six row kinds, the conversation controls, bot editing, search,
  settings, the unread endpoint, and the "nothing reaches another host, one stylesheet, one script"
  scan.
* `duned/tests/web.rs` — one full turn through the web app against `tests/fixtures/fake_acp.py`:
  pairing, login, send, SSE, the approval form answered mid-turn, and the transcript after the reload.
* `Tests/test_web_app_surface.py` — the guards that do not need a server: the token table, the
  contrast pairs, the four composer affordances, the two panes, and the parity table's completeness.

Run them:

```sh
docker run --rm -v <clone>:/repo -v /root/jobs/.cargo-cache:/cargo -w /repo/duned \
  -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/tmp/target -e CARGO_INCREMENTAL=0 \
  rust:1-slim sh -c 'cargo test --locked'
python3 -m pytest Tests -q
```
