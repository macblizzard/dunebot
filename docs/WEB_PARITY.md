# Web parity: same conversations, same face

The web app (`duned`'s `/app`) was built as a second client with its own design language and — more
importantly — **its own conversation log**. Two screenshots of the same bot at the same moment showed
two different chats, and the layout, colours, composer and message rendering all differ from the Mac
app. This is the plan to close both, in the order that matters.

## Why the conversations differed (a correctness bug, not a design choice)

* The native apps read the host's harness transcript: `GET /v1/bots/{bot}/messages`, the same rows
  the app streams and the same ones a turn writes.
* The web app used to read `$DUNE_HOME/web/conversations/<bot>.jsonl` — a file only it wrote. A
  message sent in the browser was invisible to the Mac app and to the phone, and the reverse.

**Phase 0 fixed that**, and the paragraph that used to sit here as a known gap is gone with it: the
page now reads and writes `harness_messages` through the same reader and the same writer a turn uses,
so one bot has one conversation. What follows describes what shipped.

## Why it looks different

The web page is Rust-rendered HTML (`duned/src/web/mod.rs`), with `app.css` and the same tokens the
apps draw with (Phase 1). The Mac app is SwiftUI sharing `Sources/DuneUI` components. Nothing forced
the two to agree, and the shell did not: text-only sidebar rows with no avatars or previews, a
`MODEL` row with a **Use** button instead of a model pill, an orange send button, no message action
row, no long message collapse, and a different brand header. Phases 1–2 fixed the tokens and the
shell; the composer and the transcript below are still the web app's own.

## The plan

### Phase 0 — one conversation (correctness, ships first) — **done**

What shipped, and what a reader can check:

1. **One reader.** The conversation page (`conversation()` in `duned/src/web/mod.rs`) pages
   `Store::harness_page` — the reader `GET /v1/bots/{bot}/messages` calls — and `?before=<id>` carries
   the transcript's own id, the same `cursor` that route returns. The page's event stream is still
   per-turn SSE; the *record* it describes is the transcript.
2. **One writer.** `web::turn::Registry::start` writes the owner's row and opens the answer's row with
   `Store::append_harness_message_to` before it spawns the child, and finishes that row with
   `finish_harness_message` (or removes it when the turn said nothing). So a message sent in a browser
   is a message the Mac app and the phone can page, and a failure stays the `error` event it is on the
   apps' path rather than a row in the transcript.
3. **`web/store.rs` keeps no messages.** `Message`, `Page` and the `Transcript` type are gone; what is
   left is the attachment shelf, the `marks.jsonl` labels a browser-sent message carried, and a reader
   for the legacy log. The guard `no_message_writer_lives_here` reads this file's own source and fails
   if a message writer reappears.
4. **One-time import.** `web::migrate::import_once` runs on the first render of a bot's page: every
   row of `web/conversations/<bot>.jsonl` becomes a transcript row, in the browser's own order and with
   the role it was written with, through the turn writer. The file is renamed `<bot>.jsonl.imported`
   **before** the first row is written, which is what makes a re-run import nothing; an empty,
   unreadable or absent file imports nothing and logs one line. A `Stalled` rename writes nothing at
   all — a duplicated transcript is worse than a file still waiting.
5. **Acceptance.** `the_conversation_page_draws_the_rows_the_app_route_serves` (the page's rows are
   the harness reader's rows, in order) and `a_legacy_log_is_imported_once_and_then_shown_on_both_screens`
   (import once, show once, `.jsonl` gone, `.imported` kept) in `duned/src/web/tests.rs`;
   `Tests/test_web_one_conversation.py` pins the doc sentence, the reader, the writer, and the absence
   of a second message store.

Everything below Phase 0 is unchanged by it: the same history is what makes the visual comparison
meaningful.

### Phase 1 — one set of tokens — **done**

What shipped, and what a reader can check:

1. **One declaration site.** `Tools/release/web_tokens.py` prints the `:root` block `app.css`
   carries, and `--check` validates the copy. It reads the palette from `docs/brand/tokens.css` and
   the three ramps `docs/brand/icon.svg` is painted with (`sky`, `sand`, `sun`), and every radius,
   type size and shell dimension from `Tokens.swift` / `Components.swift`. No hex, radius or size is
   typed twice: a value that is not in one of those files cannot be a web token.
2. **The copy is checked, not generated.** `app.css` holds the block so a change is visible in a
   diff; `Tests/test_web_tokens.py` fails when the copy and the sources disagree, when a colour in
   the stylesheet is outside the palette (including an `rgba()` whose RGB is not a brand colour),
   when a token is renumbered in Swift, or when the shell names a length directly instead of a
   token.
3. **The palette is the brand's**, not the previous orange-on-black: `sky #101528 / #0B1020 /
   #080B14` for the field and its raised rail, sand `#F2D9AE / #E3B77F / #C98B52`, ember `#E07A3F`,
   sun `#FFE3B8 / #F0B06A`. A filled control is a sand pill with night ink, which is the mark's own
   skin — the send button is no longer ember.
4. **`--db-quiet` is the ramp's deep sand (`#C98B52`), not the guide's `sandDeep` (`#B87A44`)**: 6.6:1
   on night against 5.3:1, for a 12 px label. Both are palette values; the deeper one is legible.

### Phase 2 — the shell — **done**

What shipped, and what a reader can check:

1. **The sidebar is the roster.** Bots are grouped under the host's own categories
   (`web/roster.rs`), read **per request** from `$DUNE_HOME/categories.json` — or from the engine's
   `bots.categories` on a host the engine owns, which is the apps' own precedence — so a bot moved in
   an app is moved here on the next page load. A group with no bots still gets its heading, and
   **Uncategorized** is always last, exactly `BotGrouping.groups`. A host with no categories is one
   heading over everything, and the markup says so (`data-note="no-categories"`).
2. **Each row is four facts**: the bot's face (a dune tile in the colour the apps' identity hash
   gives it, `web/face.rs`), its name, one line of the last thing it said and the clock reading —
   the Mac's row, not a text-only list with a bullet. The selected row gets the wash and the hairline
   the Mac fills it with.
3. **The floor is three controls**: Settings (which reaches a page), Search and the panel's toggle
   (drawn disabled, each with a title saying the web app has no search or collapse yet). Requests,
   Providers and All bots stay one click away under a **Host** heading in the list; signing out moved
   to Settings, where a session's end belongs.
4. **The header is the bot pill**: a face and a name in a capsule over the transcript, with the
   harness as its tooltip — not a bare title beside a provider chip.
5. **Acceptance.** `the_sidebar_groups_bots_by_the_hosts_own_categories` (order, counts, and a move
   read without a restart), `a_host_with_no_categories_is_one_group_and_says_so`,
   `a_sidebar_row_carries_the_face_the_name_the_preview_and_the_time`,
   `the_floor_is_the_macs_three_controls` and `the_chat_header_is_the_bot_pill` in
   `duned/src/web/tests.rs`; `Tests/test_web_shell.py` for the checklist of Mac elements, the
   one-grouping rule and the face palette/hash parity.

### Phase 3 — the composer### Phase 3 — the composer

One row, one baseline, exactly like the Mac: attach, placeholder, voice, send; the model as a pill
with its icon; the context counter inside the composer at the right (`263k/1M`, never a session
total — the same rule the apps follow). The `MODEL` label and the **Use** button go away.

### Phase 4 — the conversation

Assistant text full-width, the owner's messages right-aligned bubbles, the same timestamp row, the
action row (react, speak, copy, reply), the "Show full message · N more lines" collapse for long
replies, and blocks drawn by the same type table (`blocks.js` already exists).

### Phase 5 — a guard that stays honest

A parity checklist test enumerating each shell component and the CSS class that must exist for it, so
a new Mac control cannot ship without its web twin being at least named. Each release: two
screenshots (Mac, web) of the same bot, side by side, before the build is published.

## Order of work, and why

Phase 0 first because a shared history makes every later comparison meaningful — you cannot judge two
layouts while they show two different chats. Tokens (1) before components (2–4) because it stops the
palette diverging again mid-work. Phase 5 last but before the next release, so this gap cannot reopen
quietly.
