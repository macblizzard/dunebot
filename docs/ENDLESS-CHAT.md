# Endless chat + bot-first IA

Decisions that the code must follow. Measured facts, not preferences.

## 1. Main screen is the bot list

After pairing, the app opens on **all bots** (`profiles.list`, 15 on this host) — no drawer, no
hidden switcher. Each row: avatar initial, bot name, last message preview, latency-neutral.

Tapping a bot opens that bot's conversation. Leaving the conversation returns to the list.

## 2. One endless conversation per bot

There is **no session list** in the UI. Per bot there is exactly one conversation, and it is shared
by every paired device *and by the host itself*.

**The host owns the identity.** `duned` keeps exactly one current conversation per bot — the
`conversations` row with `archived = 0` — and every open reads it from the host. Both apps, routines,
room turns and `message_agent` between bots write into that conversation, so a routine's report or
another bot's message lands in the chat the user reads.

On open (`CanonicalBotChat.plan`, carrying out by `AppModel.endlessSession(for:)`):

- ask the host: `profiles.list` with `include_sessions`, read `canonical_session.resolved_id` — the
  **live compression tip**, because rotation compaction can leave the registry title on a row that
  is no longer the one moving. Resume it; the id is the host's own, so there is no second
  identity to reconcile;
- the host has no Bot Chat but this bot already has a conversation (session pointer, else the local
  cache) → resume it and `session.title` it `Bot Chat`: the history the user already has becomes the
  shared chat instead of being stranded behind a fresh empty one;
- neither → `session.create` with `title: "Bot Chat"`, `hidden: true`, `follow_profile_config: true`
  and the deterministic key `bot-chat:<profile>` — the same call Desktop makes.

Two failures are handled without showing the user anything, because both mean "the canonical chat
exists already": a **title conflict** on create re-reads the host and opens the row that holds the
name (never mints a twin next to it — Desktop documents this as "retry, never mint"), and a host too
old to accept `title`/`hidden` falls back to a plain create.

The session pointer (`GET`/`PUT /v1/bots/{profile}/session`, device-authenticated with a freshly
minted single-use ticket, body `{"stored_session_id": …}`) is a **cache** now, not the authority: it
still answers for the bot list's previews and for an older build or an unreadable host, and every
open publishes to it. Local cache: `UserDefaults`, key `dune.endlessSession.<botID>`, value = stored
session id. Every identity read fails open: a read that cannot be made falls back to the cache
without publishing (a value we could not see must not be clobbered), and a failed publish is logged,
never shown as a conversation error. A bot Chat read that *cannot* be made is `.unavailable`, never
`.absent` — `.absent` licenses minting a new conversation, and minting one beside a real Bot Chat is
how a client creates a second, competing chat.

A stored id that answers `4001`/`4007` is forgotten and replaced by a create, and the replacement is
published. "Reset conversation" (overflow menu, behind a confirmation) clears the local key, publishes
an empty pointer **and retires the Bot Chat on the host**: `session.archive`, which keeps the history
but stops the host treating it as this bot's chat, so the next open mints a successor that can take
the name. This is Desktop's retire semantics, not `/new` — a `/new` inside a Bot Chat is rerouted to
`/compact` there, which is what this app's separate "compact now" affordance already does. Because
the deployed `PUT` refuses a null (`422`, "never a delete"), the reset device also keeps a local
tombstone (`dune.endlessSessionReset.<botID>`) so the pointer's row cannot pull the forgotten
conversation straight back; the tombstone is retired as soon as a replacement is published, and a
create that finds the tombstoned row holding the name retires it and mints (bounded once, so two
devices resetting at each other cannot ping-pong).

### 2.1 The ceiling: rolling over at N messages

One endless conversation has no natural bound, and a resume carries the transcript. `cody`'s reached
**6,806 messages / 4.5 MB**, longer than the client's 120 s resume deadline, so it stopped opening at
all. Compaction is not the answer: it shrinks what the model *reads*, not what the transcript holds.

So at a ceiling the conversation is **rolled over**, and nothing is deleted:

- **The setting.** Settings → *Chat* → **"Start a new chat after"** — 1,000 / 2,000 / 5,000 /
  **Never**, default **2,000** (`BotChatArchive.defaultLimit`, the only 2,000 written down). Stored
  per app in `UserDefaults` (`dune.botChatCeiling`), not on the host: it is a preference about this
  app's behaviour. `AppModel.botChatCeiling` is read at the moment of each open, so a change applies
  on the next open with no restart. **Never** turns the roll off; the windowed resume is then the
  only protection.
- **The count** is the host's own: `session.list {title: "Bot Chat"}` → `live_message_count`, the
  display count (distinct `display_order`, the rows a transcript read paints). Not the denormalised
  `message_count` — that reported **675** for the same 6,806-message conversation, because compaction
  retires rows from the column while they stay in the transcript. Not the client's array either: a
  windowed resume holds a page.
- **When.** On the next open of a bot whose Bot Chat is at or past the ceiling, and after a turn
  settles if it crossed the line mid-conversation. Never while a turn is in flight (`sending`, a
  stream on that bot, an open approval, or a busy face from the tracker — which is the only one that
  sees a cron or another device's turn), and never twice for the same conversation (the list below is
  the record).
- **How**, in this order (`AppModel.rollBotChat`): `session.archive` the old row, then
  `session.set_hidden` (the host frees the unique title `Bot Chat` only for an archived **and
  hidden** conflict — the host's own title-conflict rule), then `session.create` with
  `title: "Bot Chat"` and a per-roll idempotency key (`bot-chat:<profile>:<archived id>`, so the
  host's create cannot hand back the row just archived). Then one read confirms the archived
  chat is no longer the bot's chat. Only then is the old id recorded in **Previous conversations**,
  the local key written and the bridge pointer published. A failure anywhere before that confirmation
  un-archives the old row and leaves the bot exactly where it was; the archive is journalled first
  (`dune.rollJournal.<bot>`), so a crash between the host's commit and the list write is finished
  by the next open instead of stranding an archived conversation.
- **Where the identity lands.** The successor is a canonical `Bot Chat`, so tapping the bot opens it,
  as do Desktop, the TUI, cron delivery and `message_agent`. The host writes a new session's row only
  on its first turn, so between the create and that turn `profiles.list` answers no canonical chat and
  the app's own key plus the bridge pointer carry the id (`CanonicalBotChat.plan` adopts it). The
  archived chat is listed nowhere else: `session.list` hides an archived row, which is why the list
  is the app's document.
- **Previous conversations** (the bot's own menu on both apps) lists archived chats newest first,
  each with the host's count and last-message date. Opening one resumes the real transcript; a message
  sent there is appended to *that* conversation and does not make it the bot's chat again — the row
  says so.

## 3. Compaction

**The host owns it.** Compaction is `POST /v1/bots/{bot}/conversation/compress`: rows older than the
newest four are folded, the driver summarises the unfolded transcript, and the next turn starts from
that summary. The app does not second-guess it — there is no client-side threshold and no automatic
trigger after a turn.

"Compact now" is the manual verb over that route. It surfaces a one-line notice ("conversation
compacted"), never a blocking spinner. The conversation header shows `context_used / context_max`
from the turn's own usage numbers, so the reader can see it approaching the limit.

## 4. Settings holds settings, not a device dump

Sections, in order:

| Section | Contents |
|---|---|
| Connection | host card (name, `direct`/`reconnecting`, rtt), then *Connect a server*, *Manage Devices*, *Sign out* — three actions, no more |
| Desktop | what the host's image carries (`Xvfb`, `x11vnc`, `Chromium`), whether the agent desktop is wired, and the host's own command that flips it — drawn by `Sources/DuneUI/DesktopSettingsSection.swift` on both apps |
| Chat | show reasoning toggle, expand-reasoning toggle, show tool output toggle |
| Devices | one row per device, `this phone` badge, revoke — its own sub-screen |
| About | app version + build (from `Bundle`), protocol version |

Device management moved off the top level: 20+ rows of device toggles buried the actual settings.

## 5. Bugs this batch must also fix

These are wire-verified; the payload shapes below are from the host's own event stream.

| Bug | Cause | Correct source |
|---|---|---|
| model chip shows `anthropic/claude-fable…` | reads `providers[0].models[0]` | `model.options` → `model` + `provider` (`deepseek-v4.1-flash` / `opencode-go`) |
| tool rows labelled `tool` | card built from transcript projection | `tool.start` payload `name` |
| tool rows say `No output.` | reads a key that is not sent | `tool.complete`: `result_text` → `result` → `summary` |
| reply never renders until a session switch | deltas applied to a session the view is not watching | attribute to the attached session; `message.complete` must clear streaming |
| stuck on `Thinking…` | streaming flag never cleared when no turn is in flight | clear on complete, and after a resume whose `inflight` is nil/not streaming |
| reasoning invisible | `thinking.delta` dropped | `thinking.delta` payload `{"text"}` → separate reasoning stream |

`message.delta` / `thinking.delta` / `message.complete` carry **no** `session_id`; `tool.start` /
`tool.complete` are `{tool_id, name, args?, result_text?, result?, summary?, duration_s?}`.
