# The web app

`duned` serves a browser app at **`/app`** on the same listener, same origin and same port as `/v1`.
It is the same product in a browser: the bot list, a conversation you can send into and watch stream,
attachments, and the two things that pause a bot — an approval and a request for a credential or a
choice.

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

The script is ~150 lines of plain JavaScript (one `EventSource`, one `fetch`, one textarea), embedded
with `include_str!` from `duned/src/web/assets.rs`. It is deliberately inline in Rust rather than a
`.js` file in the tree: `Tests/test_rust_first.py` treats every `.js` file as an interpreter shipped
on the runtime path, and the answer to that is not to widen the allowlist but to stop pretending
browser code is container code.

Nothing served references another host. That is both a rule and a test —
`web::assets::tests::nothing_served_reaches_another_host` and, on the served pages,
`web::tests::every_page_renders_for_a_signed_in_browser_and_reaches_no_other_host`. The CSP the daemon
sends says the same thing to the browser:

```
default-src 'none'; img-src 'self'; style-src 'self'; script-src 'self';
connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'
```

## Fixing the stylesheet or a script without a rebuild

The CSS and the two scripts are compiled into the binary, which is right for a shipped image and slow
for a one-line fix: a colour used to cost an image build and a container swap. So each of those names
is also looked for on the volume, at `<DUNE_HOME>/web/<name>` — `/data/web/` on the container:

| compiled asset | served at | volume override |
|---|---|---|
| `app.css` | `/app/assets/app.css` | `<home>/web/app.css` — `/data/web/app.css` |
| `app.js` (the client script) | `/app/assets/app.js` | `<home>/web/app.js` |
| `blocks.js` (the block renderer) | `/app/assets/blocks.js` | `<home>/web/blocks.js` |

An override wins; a name with no file falls back to the compiled copy, so a host with no `web/`
directory behaves exactly as it did before. **Nothing here writes.** The directory is never created,
no override is ever copied back into the image, and an empty `web/` changes no byte served.

A page load revalidates: these assets answer `Cache-Control: no-cache` and an `ETag` built from the
file's mtime and size, so **replace the file and refresh the page** — no restart, no container swap.
`X-Dunebot-Asset: volume` or `X-Dunebot-Asset: compiled` says which copy answered. A file caught
mid-write is never served: the previous whole copy (or the compiled one) answers until the write
settles. Nothing is watched — one `stat` per asset per request is the whole mechanism.

To confirm from a deploy script, ask the host:

```sh
curl -sS -X POST http://127.0.0.1:8788/v1/web/assets/reload \
  -H "Authorization: Bearer $(cat /data/local.token)"
# {"reloaded":["app.css"],"source":"volume"}
```

`POST /v1/web/assets/reload` re-stats every override and answers `reloaded` (the names now in force)
and `source` (`volume` when at least one is, else `compiled`). It requires a device credential — the
local token above, a device's bearer — and also answers a request from this machine's own loopback,
because it writes nothing and reads only files an operator already put there. A request that a proxy
forwarded is not loopback (`routes::proxied`), so behind `tailscale serve` the bearer is required,
exactly as on every other `/v1` route.

**This is a fast lane for a fix, not a release.** An override is for a host that is already serving
and cannot wait for a build; the same change still belongs in the repo, in `duned/assets/web/`, and
in the next image, or the next container swap silently undoes it.

## Signing in

A browser becomes a session with a **username and a password** — the same account the apps use. There
is no pairing code and no device-token form on the page any more.

1. Create the account on the host: open `/setup` on the machine itself (first boot, one screen — see
   `docs/ACCOUNTS.md` §0) or run `duned user add <name>` with no browser near it. The sign-in page says
   both, and a fresh host redirects there before it shows the form at all.
2. Sign in at `/app/login`. The handler is `accounts::create_or_login`, the same function
   `POST /v1/account/login` calls, so throttling, hashing and the failure sentence cannot drift. The
   session is a real row in `/v1/account/sessions` and can be revoked from an app.
3. An old `/app?code=…` link is **not** redeemed: it redirects to the sign-in page with the sentence
   that pairing was removed. `?token=` gets the same answer.

The host's own local token (`<state>/local.token`) is not a browser sign-in; it is the service-owned
principal on-host scripts send to `/v1`.

What the browser keeps afterwards is a session cookie, `dune_web`: `HttpOnly`, `SameSite=Strict`,
`Path=/`, seven days. It is also `Secure` when the request came through the trusted HTTPS proxy
(`tailscale serve`, whose `X-Forwarded-Proto` this process believes only when the deployment says a
proxy exists), so a plaintext request to the same host cannot present it. Loopback HTTP keeps an
ordinary cookie: marking it `Secure` there would make signing in at `127.0.0.1` loop back to the
login page. The session lives in the daemon's memory, so a restart signs everyone out. No
new credential type was added — the new part is only that a browser may hold the result in a cookie.

**First boot is the exception, and only once.** While the store holds no user, every `/app` page —
`/app/login` included — redirects to `/setup`, which creates the owner and records how the host is
reached. The moment an account exists the wizard answers `404`; there is no re-run.

**No conversation is readable without a session.** Every page is behind it; the only anonymous routes
are `/setup` (once), `/app/login` and `/app/assets/*`. `GET /app/bots`, `/app/bots/{bot}`, `/app/cards` and the
attachment pages all answer `303` to the login. `/app/bots/{bot}/events/{turn}` (the stream) and the
attachment download answer `401` rather than redirecting, because a stream cannot follow a redirect.

**CSRF.** Every state-changing form carries the session's own token in `_csrf` and is refused with
`403` without it: send, upload, approve, answer a card, dismiss a card, sign out. The comparison is
constant-time.

## What is here

| surface | route | state |
|---|---|---|
| bot list | `GET /app/bots` | every `bots/<id>` and every engine `profiles/<id>`; harness and model; live marker |
| conversation | `GET /app/bots/{bot}` | the bot's harness transcript — the same rows `GET /v1/bots/{bot}/messages` serves the apps — newest 40, `?before=<id>` for older pages |
| send | `POST /app/bots/{bot}/send` | starts one harness turn for that bot |
| streaming | `GET /app/bots/{bot}/events/{turn}` | SSE; whole turn replayed from `n=1`, then live |
| approvals | `GET`/`POST /app/bots/{bot}/approvals/{key}` | an owner request from the turn's `OwnerHub` — ACP `session/request_permission` or the harness's `ask_owner` — as a real form; the turn waits |
| attachments | `GET`/`POST /app/bots/{bot}/attachments` | 25 MB cap, stored on disk, listed, downloadable |
| secure entry | `GET /app/cards` | credential cards, masked fields, `store` writes to the vault |
| clarify | `GET /app/cards` | a `clarify` card with options, answered with the option clicked |
| first boot | `GET`/`POST /setup` | the one-time wizard: account, connection mode, host name. `404` once a user exists |
| settings | `GET /app/settings` | this host's name, and the connection mode first boot recorded, with a Change control that records only what the host is running |
| bot defaults | `GET /app/defaults`, `POST /app/defaults/soul` | the one default the host keeps — the soul every new bot is seeded with (`bot_defaults.soul`, the document the Mac's "What a new bot starts from" pane writes). Persona and memory are per bot; the page says so and links the bot panel rather than drawing a field that writes nowhere |
| categories | `GET /app/categories`, `POST /app/categories`, `POST /app/categories/rename`, `POST /app/categories/delete`, `POST /app/categories/move` | the owner's groups, created, renamed, moved one slot at a time and deleted through `categories.rs`'s own verbs on `categories.json`. A host whose engine owns the groups is one sentence and no forms (`501 engine_only` there) |
| routines | `GET /app/routines`, `GET /app/bots/{bot}/routines`, `POST /app/routines`, `POST /app/routines/update`, `POST /app/routines/toggle`, `POST /app/routines/delete` | the host's own `routines.json`: add a routine (prompt, schedule, optional zone), edit it, pause it, delete it — through `routines_host`'s handlers. The page says a routine fires only while `duned` is up, and that a missed window runs once, late |
| skills | `GET /app/bots/{bot}/skills`, `POST /app/bots/{bot}/skills/install`, `POST /app/bots/{bot}/skills/remove`, `POST /app/bots/{bot}/skills/toggle` | the skills this bot's harness loads (`GET /v1/bots/{bot}/skills`'s document); install a bundled one with the bytes the boot install writes, remove one the owner added. A bundled skill is read-only on the page and says so, because the host rewrites it at every boot |
| MCP servers | `GET /app/bots/{bot}/mcp`, `POST /app/bots/{bot}/mcp/add`, `POST /app/bots/{bot}/mcp/toggle`, `POST /app/bots/{bot}/mcp/remove` | the servers this bot's sessions are given, through `bot_mcp`'s handlers: add a stdio command or an http address, switch one off, remove one. `env`/`headers` values go in and only their key names come back |
| assets | `GET /app/assets/{file}` | CSS, JS, brand mark — embedded in the binary |

A turn is `harness::run_turn_with` — the same code `duned harness run` uses — with the shared owner
store (`harness::owner::OwnerHub`) as its `Approver`, so a permission request and an `ask_owner` call
are the same request, answered the same way. So the stream is the harness's own event stream
(`initialized`, `binding`, `session`, `update`, `approval_request`, `permission`, `turn_done`), not a
re-imagining of it. One turn per bot: a second `POST /send` while one is running is refused rather
than interleaved into the same child.

**One conversation.** The page draws the transcript the apps draw. The rows are `harness_messages`,
paged by the same reader `GET /v1/bots/{bot}/messages` calls (`Store::harness_page`), and the page
writes into it with the same two calls a turn uses (`append_harness_message_to` for the owner's row and
the answer's row, `finish_harness_message` when the answer is complete). A message sent in a browser is
a row the Mac app and the phone can page; a message sent from the Mac appears in the browser on its
next render; both show identical history for the same bot.

`duned/src/web/store.rs` therefore keeps **no messages at all**. What is left there is what is genuinely
a browser's: the attachment shelf (`$DUNE_HOME/web/attachments/<bot>/`), the labels of the files each
browser-sent message carried (`marks.jsonl` beside the shelf — the shared transcript has no attachment
column on purpose, because its rows are the words that were said), and a reader for the old per-browser
log.

That old log, `$DUNE_HOME/web/conversations/<bot>.jsonl`, is **imported once**, the first time that
bot's page is opened: every row becomes a transcript row with the role it was written with (an `error`
row from a failed turn still draws as a failure rather than as a reply), in the order the browser showed
them, through the same writer a turn uses. The file is then renamed `<bot>.jsonl.imported` — kept, not
deleted — and that rename is the once-only marker, so a second page load imports nothing. An empty,
unreadable or absent file imports nothing and says so in one log line (`duned/src/web/migrate.rs`).

## The conversation's verbs, and the controls the browser still does not have

The native apps act on a bot's conversation through four daemon routes (`docs/CONVERSATIONS.md`). The
web app now reads and writes the same conversation, so none of them is *unavailable* to it any more —
but three have no control on the page yet, and the table says which rather than implying parity:

| Verb | Route | Native apps | Web app (`/app`) |
| --- | --- | --- | --- |
| New conversation / reset | `POST /v1/bots/{bot}/conversation/reset` | yes — `/new`, `/reset`, *Reset chat* | **no** — the page has no reset control; a reset from an app empties the page on its next render |
| Rename | `PATCH /v1/bots/{bot}/conversation` | yes — inline field (Mac), name sheet (phone) | **no** — no title control on the page |
| Archive + the archive | `POST /v1/bots/{bot}/conversation/archive`, `GET /v1/bots/{bot}/conversation/archived` | yes — panel/drawer rows, read-only archive | **no** — no archive surface; the page shows the current conversation, as the apps' main screen does |
| Compact | `POST /v1/bots/{bot}/conversation/compress` | yes — `/compact`, panel row, palette | **no** — no control; the next turn still reads the summary an app's compaction wrote |
| Steer | `POST /v1/bots/{bot}/messages/{turn}/steer` | yes — a send into a running turn is a correction, with the host's `202`/`501` | **no** — one send is a new turn; a second send while one runs is refused by the page |

The stale half of this table is gone: the browser's transcript **is** the daemon's conversation now, so
a reset, a rename or a compaction performed from the Mac is visible here, and a message sent here is
visible there. What remains is the missing *control* on the page, which is a UI gap rather than a
different history.

## What is not here yet (the parity gap list)

This is a first slice that a person can use, and the list below is what it is not. Each line is a real
difference from the Mac and iOS apps, not a styling gap.

1. **No *engine* server requests.** `theme.pick`, `setup_beat`, `tour` and the rest arrive as
   JSON-RPC server requests on the relay. The web app does not sit on the relay, so those cannot
   reach it. It does answer the **harness's** owner requests (`ask_owner`: `approval`, `clarify`,
   `sudo`, `secret`, `vault.code`, `terminal.read`) through the same `OwnerHub` the HTTP turn route
   uses — one store, one timeout, two ways of drawing the card.
2. **Attachments are stored, not sent to the agent.** Upload, list and download are real, and a
   picture is drawn nowhere: the shelf is a table of name, MIME, size, date and a download link
   (`web-thumbnails`). The harness turn *would* carry the bytes — `harness/images.rs` turns an
   `@image:`/`@file:` line in the prompt into a content block, or a sentence explaining why not — but
   the page offers no way to write that line, so the bytes never reach the turn. The page records the
   label beside the row it sent (`marks.jsonl`) so nothing pretends otherwise.
3. **Markdown is drawn, and code has its copy control.** A reply is rendered by
   `duned/src/web/markdown.rs` — the apps' subset of headings, lists, quotes, fenced code (with its
   language and a Copy button) and pipe tables, plus bold/italic/inline code/links — escaped before
   it is structured, so a `<script>` in a message is text. Cards (`card.v1`) are drawn by
   `blocks.js`: `blocks`, and the `approval`, `task` and `draft-email` kinds the apps draw, so one
   message reads the same here as in the Mac and on the phone. A kind it has no renderer for keeps
   "Card not available" in one line. A2UI-only surfaces and inline attachments are still not here,
   and a message that is still streaming is drawn as plain text until the turn's reload renders it.
4. **No bot administration.** Create/rename/delete a bot, edit its persona or model, memory, notes,
   routines, icons, voice, local computers, display/takeover: all absent. The web app runs the bots
   that exist; it does not manage them. Categories are the exception in one direction only: the
   sidebar **reads** the host's own groups and files every bot under them (`duned/src/web/roster.rs`),
   so a move made in an app shows up here on the next page load — but nothing here creates, renames,
   reorders or assigns a group.
5. **Reactions and group chats are wired; message edit/delete, transfers, backup and update are
   not.** The six reactions post through `POST /app/bots/{bot}/react` into the host's own registry,
   and Read aloud / dictation use the browser's `speechSynthesis` / `SpeechRecognition`. A **group
   chat** is a real surface: the rail lists the host's rooms under the bots, a room has the same
   conversation view as a bot (the owner's line on the right, every answer naming its speaker), and
   its log is tailed while it is read (`web/rooms.rs`, `GET /app/rooms/{room}/events`). Creating a
   room, renaming it and disbanding it all go through the bodies of the `/v1/rooms` routes, so the
   browser cannot make a room the apps would refuse. The remaining verbs exist on `/v1` and have no
   web surface.
6. **No push and no notification. Unread is per browser, and only for group chats.** A room whose
   newest line is past what this browser recorded in `localStorage` is marked in the rail, and
   opening it clears the mark; a closed tab still learns nothing, and a bot has no unread state.
7. **One harness turn, no session continuity.** This slice calls `harness::run_turn_with` with
   `TurnContext::default()`: no resume id, no cancel switch, no attachments. Each send is a fresh
   child and a fresh session, and the child remembers the previous turn only through the context the
   host injects. The daemon's `/v1/bots/{bot}/messages` route already does better — it mints or
   `session/load`s one session per bot and injects the newest rows when a driver cannot load — which
   is what `chat-transcript-store` and `chat-paging` record as client work. The *history* is shared
   (see "One conversation"); the *session* is not.
8. **No streaming of tool activity.** Tool-call updates are on the wire but not drawn: the page shows
   the assistant's text and the approval form, not a running tool log.
9. **Sessions do not survive a restart** (they are in memory), and there is no "remember this browser"
    beyond the seven-day cookie.
10. **No i18n, no themes, no keyboard shortcuts beyond Enter-to-send.** The page listens for one key
    (`duned/src/web/assets.rs`: Enter sends, Shift+Enter is a newline, IME composition is respected).
    No command palette, no reply jump, no re-recordable table.

### Against the feature map

`docs/PARITY.md` carries one row per surface under **Web app** (`web-*`), each with a status, so the
gap list above and the map cannot drift apart. The eight surfaces the browser has are `WORKS_AS_IS`
— `web-signin`, `web-bots`, `web-chat`, `web-approvals`, `web-cards`, `web-attachments`,
`web-paging`, `web-routines` — and these are the ones it does not:

| row | status | the difference from the native apps |
|---|---|---|
| `web-voice` | `NEEDS_APP_WORK` | `/v1/voice/transcribe` and `/v1/voice/synthesize` are ready; the page has no recorder, no VAD loop, no barge-in and no read-aloud. |
| `web-computer` | `NEEDS_APP_WORK` | `/app/bots/{bot}/computer` draws the status, Start and Stop, and the newest frame every two seconds through the same `/v1/display/*` handlers the pane calls; a live RFB viewer, input and the take-over switch are still the apps'. |
| `web-push` | `NEEDS_DAEMON_WORK` | The watcher pushes to Bark and still polls `state.db`; a closed tab learns nothing, and there is no Web Push subscription to send to. |
| `web-vault` | `NEEDS_APP_WORK` | `/v1/vault` lists, edits and deletes without ever returning a value; the page has no vault surface. |
| `web-pets` | `NEEDS_APP_WORK` | A pet is a macOS panel and an iOS widget; the bot list's live marker is all the activity a browser sees. |
| `web-live-activity` | `NEEDS_APP_WORK` | A tab has no Live Activity and no Dynamic Island, and it does not even set a title-bar count. |
| `web-shortcuts` | `NEEDS_APP_WORK` | One keydown listener: Enter to send. No palette, no re-recording. |
| `web-thumbnails` | `NEEDS_APP_WORK` | Pictures are never drawn and nothing is cached: every look is a download. |

## Testing

* `duned/src/web/tests.rs` — one test per page, the auth refusals, the CSRF refusals on every
  state-changing form, an upload, a stored credential answer, a clarify answer, paging, and the
  "nothing reaches another host" scan. Two of them are the contract of **one conversation**:
  `the_conversation_page_draws_the_rows_the_app_route_serves` (the page's rows are the harness
  reader's rows, in its order) and `a_legacy_log_is_imported_once_and_then_shown_on_both_screens` (an
  old `.jsonl` lands in the transcript once, and a re-render adds nothing).
* `duned/tests/web.rs` — one full turn through the web app against `tests/fixtures/fake_acp.pl`:
  login, send, SSE, the approval form answered mid-turn, the transcript after the reload, and the rows
  that turn left in `harness_messages` — read straight out of `bridge.db`, because that table is what
  `GET /v1/bots/{bot}/messages` serves the apps. It skips when `perl` is absent (the fixture is a Perl
  program), and says so.
* `Tests/test_web_one_conversation.py` — the guard. It fails if `duned/src/web/store.rs` grows a
  message writer again, if the conversation page stops calling `Store::harness_page`, if the turn
  stops writing through `append_harness_message_to`, or if the document starts describing a private
  browser transcript again.

Run them:

```sh
docker run --rm -v <clone>:/repo -v /root/jobs/.cargo-cache:/cargo -w /repo/duned \
  -e CARGO_HOME=/cargo -e CARGO_TARGET_DIR=/tmp/target -e CARGO_INCREMENTAL=0 \
  rust:1-slim sh -c 'cargo test --locked'
```

## The cost, measured

Adding the web app added no crate that runs at runtime: `maud` is a proc-macro (build-time only), and
`axum`'s `multipart`/`reqwest`'s `stream` features are features of crates already linked. The binary
delta and the embedded asset bytes are in the table below; see `docs/WEB-APP.md` in the release notes
for the method (`size` on the release binary, before and after).

| | bytes |
|---|---|
| CSS (`duned/assets/web/app.css`) | 8,467 |
| script (`duned/src/web/assets.rs`) | 4,101 |
| brand mark (`duned/assets/web/mark.svg`) | 912 |
| **embedded assets** | **13,480** |
| release binary delta | measured with `size` on the release binary, before and after |

One thing this slice fixed on the way through: `harness::drive` could lose the agent's last frames.
`select!` is free to take the prompt's reply before the `session/update` frames queued behind it, and
the CLI never noticed because it prints as it goes. A page that stops at `turn_done` then reloads into
a conversation missing its last sentence — which is exactly how the web integration test found it. The
turn loop now drains what is queued before declaring the turn done.
