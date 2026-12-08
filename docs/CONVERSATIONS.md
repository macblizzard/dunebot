# Conversations

A Dunebot host runs **one endless conversation per bot**. That is the owner's stated preference — there
is no session list in the UI and no "new chat" button — so a *session capability* on this host is the
bot's conversation and nothing else. The daemon implements each capability over its own store, and
the apps call these routes over HTTP.

All of them sit on the same `/v1` surface as everything else: a device ticket (or the on-host local
token) in the `Authorization` header, `{"detail": …}` (or `{"error", "detail"}`) for a refusal, and a
harness-bound bot in the path. A bot with no `bots/{bot}/harness/binding.json` answers `404 no such
bot`: there is no other runtime to hand its conversation to.

## The capabilities

| Capability | Route | What it does to **history** | What it does to **context** |
| --- | --- | --- | --- |
| `session.create` — start a fresh conversation | `POST /v1/bots/{bot}/conversation/reset` | Archives the current conversation: its rows stay in `harness_messages` under its own id, and the new conversation gets a new id. Nothing is deleted. | Empty of history. The next turn is a `session/new` with no summary, no injected rows and no ACP resume id — the id is forgotten, so no conversation is carried over. The standing block still arrives with its first prompt, as for any new session. |
| `session.title` — rename a conversation | `PATCH /v1/bots/{bot}/conversation` with `{"title": "…"}` | Nothing. A rename is **not** a message; the transcript does not grow a row (tested). | Nothing. |
| `session.set_hidden` — hide a conversation | `PATCH /v1/bots/{bot}/conversation` with `{"hidden": true}` | Nothing. | Nothing. The flag is on the conversation, and the roster reports it. |
| `session.archive` / `session.close` — put a conversation away | `POST /v1/bots/{bot}/conversation/archive` | Archives the current conversation and starts an empty one, exactly like a reset. Refused (`409 empty_conversation`) when there is nothing to keep. | Empty, as a reset. |
| — list the archive | `GET /v1/bots/{bot}/conversation/archived` | Reads only: title, hidden flag, message count, first/last timestamps, archived-at, newest first. | Nothing. |
| `session.steer` — correct a running turn | `POST /v1/bots/{bot}/messages/{turn}/steer` | On a driver that takes a mid-turn prompt: the correction is the owner's own `user` row **at the point it was sent**, inside the turn — the row that was streaming is finished, the correction is written, a fresh assistant row opens for the rest. On every other driver the row is written at once and the words wait in a host-side queue, firing as the next turn in the same conversation. | None to the history: either a second `session/prompt` on the live session, so the model sees it mid-turn, or a turn of its own straight after. A correction's own attachments run the same pipeline as the first prompt — `@image:`/`@file:` references parsed out, the negotiated `image_blocks` or `text_fallback` route, the files granted for `fs_read`, and an `attachments` event carrying `steer: true`. |
| `session.compress` — compact a long conversation | `POST /v1/bots/{bot}/conversation/compress` | **Keeps every row.** Rows older than the newest four are marked `folded = 1`; the transcript route still pages all of them. | Replaced. The driver summarises the unfolded transcript, the summary becomes the conversation's base context, and the resume id is cleared so the next turn starts a fresh session injected with *summary + the newest unfolded rows* instead of the whole history; the standing block arrives with that session's first prompt. |
| `skills.manage` — read/edit the bot's instructions | `GET\|PUT /v1/bots/{bot}/instructions`, `GET\|PUT /v1/bots/{bot}/instructions/{name}` | Nothing. Instructions are never transcript rows. | The persona is `binding.json`'s own `persona` field (so a PUT is what the **next** turn reads); a named document is one 0600 file under `bots/{bot}/harness/instructions/`, carried in the session's standing block (`prompt_delivery`): a new session gets the block with its first prompt, and a later turn sends it again only when the text changed (a different hash) or after twelve turns without one. It is not replayed into every turn. |

## Shapes

```text
POST  /v1/bots/{bot}/conversation/reset
  200 {bot, session_id, status:"fresh",
       conversation: {session_id, title, hidden, archived, created_at, updated_at, archived_at, compressed},
       archived: {session_id, title, hidden, messages, archived_at} | null,
       roster:   {…the GET /v1/bots row…}}
  404  no such bot · 409 turn_running · 401 no ticket

PATCH /v1/bots/{bot}/conversation      {"title": "…" | null, "hidden": true|false}
  200 {bot, conversation: {…}}
  422  no title and no hidden, an unknown key, or a title over 200 characters

POST  /v1/bots/{bot}/conversation/archive
  200 {bot, session_id, status:"fresh", conversation:{…}, archived:{…, messages}, roster:{…}}
  409  empty_conversation · 409 turn_running

GET   /v1/bots/{bot}/conversation/archived
  200 {bot, count, archived: [{session_id, title, hidden, messages, first_at, last_at,
                               created_at, archived_at}]}

POST  /v1/bots/{bot}/conversation/compress
  200 {bot, session_id, summary, summary_chars, folded, kept, total, resume_id:null, next_turn}
  409  empty_conversation (nothing unfolded) · 409 turn_running
  502  compress_failed / compress_empty (the driver refused or said nothing)

POST  /v1/bots/{bot}/messages/{turn_id}/steer      {"text": "…"}
  202 {bot, turn_id, steered:true, text, at}                    -- into the running turn
  202 {bot, turn_id, steered:false, queued:true, position:n, text, at}   -- waiting behind it
  404 no_running_turn · 409 turn_mismatch · 409 turn_ended · 504 steer_timeout
  429 queue_full (the bound and the position, in the sentence)
  501 steer_unsupported (no app behind this turn to queue for — see below)
  502 steer_failed (the driver's pipe refused the frame)

GET   /v1/bots/{bot}/instructions                  -> {bot, persona, documents, count}
PUT   /v1/bots/{bot}/instructions                  {"text": "…"} -> {bot, persona}
GET   /v1/bots/{bot}/instructions/{name}           -> {bot, document}    (name = "persona" or a document)
PUT   /v1/bots/{bot}/instructions/{name}           {"text": "…"} -> {bot, document}
  422  an invalid name, or text over the limit (persona 32 KiB, document 64 KiB)
  404  no such document / no such bot
  409  a symlinked document (refused, never written through) · too many documents
```

## What a steer actually does, per driver

ACP v1 has **no steering notification**. One `session/prompt` is one request, and its reply is the end of
the turn; `session/cancel` is the only mid-turn frame the protocol defines, and cancelling then
re-prompting is not a correction — it throws the answer away.

So the only honest mechanism is a **second `session/prompt` on the same session while the first is in
flight**, which a driver may queue instead of refusing. That is a property of the CLI, not of the
protocol, so it is a column in the driver table (`drivers::Capabilities::session_steer`) and only a
driver that has been *seen* to queue one claims it:

| Driver | `session_steer` | What `POST …/steer` answers |
| --- | --- | --- |
| `omp` | `true` | `202 {steered: true}` — said into the running turn, a `user` row at the point it was sent |
| `opencode` | `false` | `202 {steered: false, queued: true, position: n}` — the host keeps the words and fires them as the next turn |
| `codex` | `false` | the same as `opencode` |
| `dsh` | `false` | the same as `opencode` |

The flag decides **where the words go**, not whether the owner may speak. On a driver without it the
message is queued on the host: the row is written at once (marked `queued` by `GET …/messages`), the
answer carries its `position`, and it fires as the next turn in the same conversation when the running
one ends — answered, failed or cancelled. Eight waiting messages is the bound; past it the route
answers `429 queue_full` naming the bound and the position it refused. See
[`HARNESS.md`](HARNESS.md#mid-turn-messages-steer-or-queue).

`501 steer_unsupported` is still the answer, but only for a slot with **no app behind it** — a
routine's turn, a room turn, a compaction — where nothing would fire the queue or draw it. A driver
that cannot take a mid-turn prompt always takes the message.

When a driver is observed taking one mid-turn, set the flag on its table entry; the route then hands the
text to the running turn, the turn loop writes `session_prompt_start` (the correction's own request, whose
reply is kept) and emits the `steer` event, the row is written, and **only then** does the route answer
`202`. A `202` therefore means "said and recorded", never "accepted, maybe later". A driver may queue that
prompt behind the turn's own or, as `omp` does, end the in-flight prompt `cancelled` and answer the
correction as the continuation; in both cases the correction's reply is the rest of the turn, so the turn
does not end on the interruption.

## The store

Schema 3 (`store::SCHEMA_V3`) adds one table and two columns; an older `bridge.db` upgrades in place on
the next boot.

```text
conversations(id PK, bot, title, hidden, archived, resume_id, base_context,
              created_at, updated_at, archived_at)
  unique partial index on (bot) WHERE archived = 0   -- one current conversation per bot
harness_messages.conversation_id TEXT NOT NULL DEFAULT ''   -- which conversation the words belong to
harness_messages.folded          INTEGER NOT NULL DEFAULT 0 -- folded into the summary, never deleted
```

* The first conversation is `harness-<bot>` — the id the transcript route has always reported, and the id
  an upgraded database's existing rows are migrated under. Every later one is `conversation-<token>`.
* `resume_id` is the ACP session id a `loadSession` driver offered. A reset or an archive drops it with the
  conversation; a compaction clears it.
* `base_context` is the summary a compaction stored. It is **not** returned by the transcript route — the
  summary is context, not something the owner said.
* `title` and `hidden` live here, never in `harness_messages`: a rename must not be a message the bot can
  read, and the transcript's rows are only ever the words that were said.

## Why the transcript still reads right

`GET /v1/bots/{bot}/messages` only pages the **current** conversation (`conversations.archived = 0`), so a
reset or an archive makes the transcript empty without touching a row. The archived rows are still there
and are counted by the archive route. Unread counts and the roster preview follow the same rule: after a
reset the bot has no last line and no badge, because the conversation it had is no longer the one it is
having.

A compaction does not change what the transcript route returns: every original row is still paged. What
changes is the *context* injected into the next turn — the summary plus the newest unfolded rows — which is
why `harness_recent` skips `folded = 1`.

## Rooms have conversations of their own

A group chat's turn does not speak in the member's chat conversation. Each `(room, member)` has its own
conversation, mapped in `room_conversations` and minted `archived = 1` (id `room-<token>`), so it can never
take the bot's current slot and its rows never page into the direct chat, the roster preview, search or the
context a chat turn is injected with. `room_events` stays the room's own log; the room's conversation only
holds what that member was asked and answered while in it. A room's conversation is left out of
`GET /v1/bots/{bot}/conversation/archived`: it is not part of the owner's chat history.
