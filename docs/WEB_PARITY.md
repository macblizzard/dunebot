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

The web page is Rust-rendered HTML (`duned/src/web/mod.rs`, ~2.7k lines) with `app.css` (656 lines)
and its own accent colour. The Mac app is SwiftUI sharing `Sources/DuneUI` components. Nothing forces
the two to agree, so they don't: text-only sidebar rows with no avatars or previews, a `MODEL` row
with a **Use** button instead of a model pill, an orange send button, no message action row, no long
message collapse, and a different brand header.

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

### Phase 1 — one set of tokens

`Sources/DuneUI/Tokens.swift` and `app.css` must not carry two palettes. Emit the web's CSS custom
properties from the same values (a small `Tools/release/web_tokens.py` that prints/validates them),
and add `Tests/test_web_tokens.py`: every colour, radius and type size used by the shell must match
its Swift counterpart by name. Drift then fails a test instead of needing a screenshot review.

### Phase 2 — the shell

Sidebar: grouped by category with the counts the apps show, each row a bot with its avatar tile, its
name, a one-line latest-message preview and a timestamp; the selected row highlighted the same way.
Footer: the same three controls (settings, search, sidebar toggle). Header: the bot pill with avatar
and name, as on the Mac, rather than a bare title plus a provider pill.

### Phase 3 — the composer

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
