# Conversations

A Dunebot host runs **one endless conversation per bot**. That is the owner's stated preference — there
is no session list in the UI and no "new chat" button — so a *session capability* on this host is the
bot's conversation and nothing else. These routes are what the apps used to get from an engine
(`session.title`, `session.archive`, `session.close`, `session.set_hidden`, `session.create`,
`session.steer`, `session.compress`, `skills.manage`), implemented by the daemon and read from its own
store.

All of them sit on the same `/v1` surface as everything else: a device ticket (or the on-host local
token) in the `Authorization` header, `{"detail": …}` (or `{"error", "detail"}`) for a refusal, and a
harness-bound bot in the path. A bot without a binding runs on the engine, and its conversation is
`session.*` over the socket — these routes answer `404` with a sentence saying so rather than pretending.

## The capabilities

| Capability (engine name) | Route | What it does to **history** | What it does to **context** |
| --- | --- | --- | --- |
| `session.create` — start a fresh conversation | `POST /v1/bots/{bot}/conversation/reset` | Archives the current conversation: its rows stay in `harness_messages` under its own id, and the new conversation gets a new id. Nothing is deleted. | Empty. The next turn is a `session/new` with no summary, no injected rows and no ACP resume id — the id is forgotten, so nothing is carried over. |
| `session.title` — rename a conversation | `PATCH /v1/bots/{bot}/conversation` with `{"title": "…"}` | Nothing. A rename is **not** a message; the transcript does not grow a row (tested). | Nothing. |
| `session.set_hidden` — hide a conversation | `PATCH /v1/bots/{bot}/conversation` with `{"hidden": true}` | Nothing. | Nothing. The flag is on the conversation, and the roster reports it. |
| `session.archive` / `session.close` — put a conversation away | `POST /v1/bots/{bot}/conversation/archive` | Archives the current conversation and starts an empty one, exactly like a reset. Refused (`409 empty_conversation`) when there is nothing to keep. | Empty, as a reset. |
| — list the archive | `GET /v1/bots/{bot}/conversation/archived` | Reads only: title, hidden flag, message count, first/last timestamps, archived-at, newest first. | Nothing. |
| `session.steer` — correct a running turn | `POST /v1/bots/{bot}/messages/{turn}/steer` | Appends the correction as the owner's own `user` row **at the point it was sent**, inside the turn: the row that was streaming is finished, the correction is written, a fresh assistant row opens for the rest. | None: the correction is a second `session/prompt` on the live session, so the model sees it mid-turn. |
| `session.compress` — compact a long conversation | `POST /v1/bots/{bot}/conversation/compress` | **Keeps every row.** Rows older than the newest four are marked `folded = 1`; the transcript route still pages all of them. | Replaced. The driver summarises the unfolded transcript, the summary becomes the conversation's base context, and the resume id is cleared so the next turn starts a fresh session injected with *summary + the newest unfolded rows* instead of the whole history. |
| `skills.manage` — read/edit the bot's instructions | `GET\|PUT /v1/bots/{bot}/instructions`, `GET\|PUT /v1/bots/{bot}/instructions/{name}` | Nothing. Instructions are never transcript rows. | The persona is `binding.json`'s own `persona` field (so a PUT is what the **next** turn reads); a named document is one 0600 file under `bots/{bot}/harness/instructions/`, injected into the turn's context after the summary and before the recent rows. |

## Shapes

```text
POST  /v1/bots/{bot}/conversation/reset
  200 {bot, session_id, status:"fresh",
       conversation: {session_id, title, hidden, archived, created_at, updated_at, archived_at, compressed},
       archived: {session_id, title, hidden, messages, archived_at} | null,
       roster:   {…the GET /v1/bots row…}}
  404  the bot runs on the engine · 409 turn_running · 401 no ticket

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
  202 {bot, turn_id, steered:true, text, at}
  404 no_running_turn · 409 turn_mismatch · 409 turn_ended · 504 steer_timeout
  501 steer_unsupported (this driver cannot be steered — see below)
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
protocol, so it is a column in the driver table (`drivers::Capabilities::session_steer`) and nobody has
observed either shipped driver doing it:

| Driver | `session_steer` | What `POST …/steer` answers |
| --- | --- | --- |
| `opencode` | `false` | `501 steer_unsupported`, with a sentence naming the driver and saying the correction was **not** dropped into the conversation |
| `omp` | `false` | the same |

When a driver is observed queueing one, set the flag on its table entry; the route then hands the text to
the running turn, the turn loop writes `session_prompt_queued` (a request with an id nobody waits on — the
agent's reply is dropped) and emits the `steer` event, the row is written, and **only then** does the
route answer `202`. A `202` therefore means "said and recorded", never "accepted, maybe later". A driver
that cannot be steered is never silently ignored: the owner gets a `501` they can act on.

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
