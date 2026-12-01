# Web parity: same conversations, same face

The web app (`duned`'s `/app`) was built as a second client with its own design language and — more
importantly — **its own conversation log**. Two screenshots of the same bot at the same moment show
two different chats, and the layout, colours, composer and message rendering all differ from the Mac
app. This is the plan to close both, in the order that matters.

## Why the conversations differ (a correctness bug, not a design choice)

* The native apps read the host's harness transcript: `GET /v1/bots/{bot}/messages`, the same rows
  the app streams and the same ones a turn writes.
* The web app reads `$DUNE_HOME/web/conversations/<bot>.jsonl` — a file only it writes. A message
  sent in the browser is invisible to the Mac app and to the phone, and the reverse.

`duned/src/web/store.rs` documents this as a known gap ("two different conversations until the
harness path grows a shared session store"). It is the first thing to fix: **a client that disagrees
about the conversation is not a client**, whatever it looks like.

## Why it looks different

The web page is Rust-rendered HTML (`duned/src/web/mod.rs`, ~2.7k lines) with `app.css` (656 lines)
and its own accent colour. The Mac app is SwiftUI sharing `Sources/DuneUI` components. Nothing forces
the two to agree, so they don't: text-only sidebar rows with no avatars or previews, a `MODEL` row
with a **Use** button instead of a model pill, an orange send button, no message action row, no long
message collapse, and a different brand header.

## The plan

### Phase 0 — one conversation (correctness, ships first)

1. The web conversation page and its actions read and write the **harness transcript**
   (`/v1/bots/{bot}/messages`, the events stream, and the same send/steer routes the apps use).
2. `web/store.rs` stops being a transcript: it keeps only what is genuinely the browser's — the
   attachment manifest for a pending message — and its `Transcript` type is deleted or reduced to
   that.
3. One-time migration: if `web/conversations/<bot>.jsonl` has rows, import them as transcript rows
   on first boot so history is not lost, then rename the file `.imported`.
4. Acceptance: send from the browser → the row appears in the Mac app and on the phone; send from the
   Mac app → it appears in the browser after a reload; both show identical history for the same bot.
   A Rust test asserts the web page's rows come from the harness reader, and a guard fails if
   `web/store.rs` grows a second message writer again.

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
