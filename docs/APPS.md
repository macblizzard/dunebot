# Installing the apps

Both apps are unsigned. That is a deliberate, stated trade-off until there is an Apple developer
account behind the project: the cost is a few extra taps on first install, and no recurring fee for
a client that talks only to your own machine.

## Current published versions

As of 2 Jan 2027, the latest published host and web release is **duned 0.11.75**. Its host image includes **pywinrm** by default, reliable Bark reply previews/retries, and desktop/browser child-process reaping so zombies cannot exhaust process slots. There is no
separate web-app version. The current published **iOS app is 0.1.876 (build 876)**; the current
published **macOS app is 0.1.848 (build 848)** — this cut was iOS-only, so the Mac build did not
change. The 0.1.876 iOS cut adds visible secret editing, a confirmed revoke-and-remove-all-other-devices cleanup, and keeps a newly selected quote out of Cancel and send. It includes the 0.1.875 iOS cut (quoted reply context during active-turn steering and busy-turn recovery) and the 0.1.874 iOS cut restores visible approval-card loading, adds explicit read retry, measures approval/task cards at their rendered height to prevent clipped controls, and resolves known legacy relay senders to their bot names and avatars. It also includes draft/attachment/reply recovery, queue race protection, corrected Atlas attribution, readable notifications and retained completion Live Activities. It preserves the unread count inside one glass back capsule, a full tool-call
details modal (copyable invocation and output, raw JSON for error fields, honest missing-data
states; group headers still expand/collapse), and anchored attachment menus with outside-tap
dismissal. It keeps the 0.1.866 unsent-draft protections, 0.1.865 live frosted chat header,
native soft group scroll edge, group attachments/HEIC conversion, immutable outbox, verified
offline attachment cache/viewer and transcript row-cropping fix.
[Host and web release](https://github.com/macblizzard/dunebot-releases/releases/tag/duned-v0.11.75) ·
[iOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.876) ·
[macOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.848) ·
[All releases](https://github.com/macblizzard/dunebot-releases/releases).

## iOS

The release page carries an unsigned `.ipa`; you sign it with your own certificate.

1. Install **AltStore** ([altstore.io](https://altstore.io)) or **SideStore**
   ([sidestore.io](https://sidestore.io)) following their setup for your device.
2. Add this source to the app:
   `https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json`
3. Install **Dunebot** from the source.

If you prefer to install the `.ipa` by hand, any signing tool that accepts an unsigned IPA works
(Sideloadly, Feather, or Xcode with a free Apple ID).

**The caveat, plainly:** a free Apple ID signs for ~7 days and then the app stops launching until it
is re-signed. AltStore/SideStore re-sign automatically in the background while you are on the same
network as the AltServer/SideServer; a paid developer account ($99/yr) extends that to a year. The
app itself needs no account, no Apple service and no internet beyond your tailnet.

## macOS

1. Download `Dunebot-macOS-0.1.848.dmg` from the [current macOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.848).
   Open it and drag **Dunebot** onto the **Applications** shortcut.
2. The app is unsigned, so macOS quarantines it on first launch. Authorise it once, either way:

   ```bash
   # the quiet way, in Terminal
   xattr -dr com.apple.quarantine /Applications/Dunebot.app
   ```

   or by hand: right-click `Dunebot` → **Open** → **Open** again. macOS remembers the choice, so this
   is a first-launch step and not a routine one. If you move or re-download the app, the mark comes
   back with the new copy — run the command again.
3. The first launch opens on the two onboarding screens described under **One way in: sign in**
   below: the host's install command, then its address with the username and password you created
   on the host's `/setup` page.

macOS 14+ is required (SwiftUI features the shell relies on).

### Start at login

Settings → **Computer** → **Startup** → **Open Dunebot at login** registers the app with
`SMAppService`, so the computer-use socket comes back after a reboot without opening the app by
hand. It opens the app at login; it does **not** wake a sleeping Mac — the app reconnects by itself
when the Mac wakes, which is a different thing.

## One way in: sign in

There is **one way into a host**, and one credential path on the device: a username and a password.
Create the account on the host with `duned user add <name>`; there is no default account.

| Way in | What you do | What is stored | What it is good for |
|---|---|---|---|
| **Sign in** | the host's address, your username and your password (`POST /v1/account/login`) | the account **session token** and its id, in the Keychain — or the `0600` `pairing.json` file an unsigned Mac falls back to — and the username, which is not a secret | from anywhere the host is reachable |

The record is **one per host** (`PairingAddress` on the Mac, `PairedHost` + Keychain on the phone).
`HostCredential` holds an `.account` source for it. Nothing above the credential layer can tell a
session from a credential written before pairing was removed: the roster, a conversation, the
providers, the settings and the device list are the same code.

A fresh install opens on the **connect** screen, and there is no other way in. **No pairing code is minted, pasted or scanned** anywhere on it.

**On the Mac that is the whole flow.** The screen's first question is **where the host is**.
**This Mac** shows what the host uses, a **Set up this Mac** button that pulls and starts the one
container (duned, the four harnesses, the bot desktop and the bot browser), and the account fields.
If Docker is missing, the same card offers **Docker Desktop**, **Colima** and **OrbStack**; the app
downloads, installs and starts the chosen one and shows a single progress screen meanwhile, then
returns to **Set up this Mac**. Nothing on that path needs a terminal or the host's own `/setup`
page: once the container answers, the username and password create the first account through
`POST /v1/account/login`, and the button says **Create account & connect** while the host reports that
it has no account. The requirements are advice: Docker memory is not checked, and the host starts
below 2 GB. **Another machine** keeps the address form and the link to that host's own `/setup` page.
The old command list is folded under **Setting up a host on that machine**, because a host elsewhere
still has to be installed there once.

**On the iPhone there are two pages**, moved between with a paged slide: **Continue to connect** pushes
forward, **Back** in the bar pulls the first page back.

### 1. Set up your host

The first phone page is not a form: there is nothing yet to fill in. It says how the host is
installed and what happens the first time it is opened.

- **The command.** One line, with a **Copy** button:
  `git clone https://github.com/macblizzard/dunebot && cd dunebot/deploy/docker && docker compose up -d`
  Docker is the only requirement; the compose file pulls the published image (and builds from the
  checkout when it cannot), and the container keeps everything in a volume named `duned-data`.
- **The setup page.** A container host with no user shows its own `/setup` page when it is opened,
  and asks the owner to create the first username and password there. The screen carries the address
  for the machine in front of you (`http://127.0.0.1:8788/setup`, also copy-able) and says that from
  another machine it is the address you will type next, plus `/setup`. That account is what the app
  signs in with — the phone cannot create it and does not pretend to.
- **Connection security.** LAN HTTP is unencrypted. Use it only on a trusted network; for access from
  elsewhere, add the `tailscale` compose profile and use the host's HTTPS `https://…ts.net` address.
- **Continue to connect** opens the address and account form. It does not claim that setup succeeded;
  the next page checks that the host answers when you tap **Connect**. If the host already exists,
  this is the route to use.

### 2. Connect

One address field, a username, a password, **Connect** — and, under them, the hosts this device has
saved before, when there are any (one tap fills the form; a row with no credential says
*Signed out* rather than pretending).

**What the address field accepts.** `host:port`, `http://…` and `https://…`, normalised to an
origin: the scheme defaults to `https` (except on this machine, where it is `http`), the host is
lower-cased, a default port is dropped. It **refuses**, with a sentence rather than a generic
failure:

| Typed | Answer |
|---|---|
| `https://dune.example.ts.net/setup` | "Leave the path off — the host is `https://dune.example.ts.net`, not the page on it. Open `/setup` in a browser instead." |
| `dune.example.ts.net ?code=…` | "An address has no spaces — paste just the host…" |
| `https://host/?ticket=…` | "Leave the `?…` off — this field wants the host's origin only…" |
| `http://192.168.1.10:8788` | "A host on your network has to be `https://`. Plain `http://` is only accepted for this machine." |

Once the address parses, a link beside the field opens that host's `/setup` page — the same page
step one described, on the address actually chosen.

**How a failure surfaces.** The host's own words, never a generic error:

- **401 / 403** — the host's `detail` (`incorrect username or password`), shown verbatim.
- **429** — the host's throttle sentence, verbatim.
- **Unreachable** — "Could not reach that address (…). Check the host is running and that this
  device is on the same network — or the same tailnet."
- **Not a Dunebot host** — `GET /v1/health` is checked *before* the password travels: an address
  that answers with something else says "That address answers, but it is not a Dunebot host…",
  instead of sending a password to it and blaming the password.
- **A refused address** — a path, a query or a space is answered beside the field with the sentence
  in the table above, and nothing is sent.

**On success** the host is remembered, its credential goes to the Keychain (or the `0600` file an
unsigned Mac build falls back to), and the app drops straight into itself — no third screen, no
"finish" button.

### The honest limits

These are stated on the screen, not discovered later:

- The address must be **reachable from this device**. A LAN address works on your own network and
  nowhere else; `127.0.0.1` is the machine the app is running on, which for a phone means the phone.
- A **tailnet** address needs Tailscale running on *this device* as well as on the host. The address
  is not a password-protected public URL.
- The account must exist. On the iPhone, `/setup` is one-time: on a host that already has a user it
  answers 404 and the account already exists — sign in, or create another one on the host. On the
  Mac's **This Mac** path the app creates that first account from the fields on screen; `/setup` is
  never opened.
- Nothing is stored until the host answers the sign-in. A failed attempt leaves no record behind.

### After the first connection

Onboarding is **never shown again for that host**. Reaching the screens afterwards is only ever
Settings → Connection:

Three actions, and only three:

- **Connect a server** — *Add a host*: page two on its own (the host is installed already), adding a
  host *beside* the first. The same page lists the hosts already saved, so it is also how a host that is signed
  out is signed back in: there is no separate **Sign in** row. The install instructions stay on that
  screen, folded under **Setting up a host**.
- **Manage Devices** — the host's device list, on its own window, revocable from there.
- **Sign out** — forgets that host's credential and keeps its row in the saved list, marked
  *signed out*, so coming back is a password rather than an address typed from memory. The app
  returns to the connect page for it.

There is no **Disconnect**: the wire redials on its own, and an explicit disconnect is a menu-bar
command for anyone who wants to stop it by hand. Saved hosts below the three actions are rows, not
buttons — a press opens (or signs in to) that host, and the two quiet words beside it: **Rename**
gives the row the name you want to see everywhere the app says the host's name (clearing it puts the
host's own first label back — the address and the sign-in are untouched), and **Forget** removes the
row.

When the open host is the container this Mac installed, the host card also carries **Remove this
host**: one press, one confirmation, and everything the app put there goes — `docker rm -f
dunebot-local`, the `dunebot-local-data` volume (bots, the account, every transcript) and the cached
image. This Mac then signs out and forgets the row, because a saved host whose container is gone can
only ever say "can't reach the host". The dialog says what is being deleted before the press; there
is no undo, and setting the host up again starts from nothing.

**The phone carries the same three** (Settings → Connection: *Connect a server*, *Manage Devices*,
*Sign out*), and the same **Rename** on a saved host's row.

**One panel per kind of thing, in both apps.** *Skills* holds the folders the bot's harness loads
(`GET /v1/bots/{bot}/skills`) and nothing else: name, the one line its `SKILL.md` says about itself,
a switch that sets it aside, **Add skill**, the filter, the refresh and Done — titled `Skills · <bot>`.
*Soul and persona* holds the bot's persona (`binding.json`, `PUT /v1/bots/{bot}/instructions`) and its
`soul` document (`PUT /v1/bots/{bot}/instructions/soul`), one labelled field each, with a "not written
yet" sentence where one is empty. *Memory* holds the `memory` and `user` documents
(`/v1/bots/{bot}/instructions/memory` and `/user`). *MCP* holds the servers a session is given. No
panel lists another panel's documents, and none calls a document a skill.

### Several hosts

Each saved host keeps its own credential, its own last-opened bot and its own conversation cache,
all keyed by the host's origin, so signing in to a second host never overwrites the first. A launch
with **one** saved host and a valid credential goes straight in. A launch with **more than one**
shows a **host picker** first: each row is the name, the origin, whether it is signed in, and a
Tailscale / LAN / this-machine badge derived from the URL. Tapping a signed-in row switches to it (a
credential switch — nothing is signed out on either host); tapping a signed-out row opens the
connect page for that address; **Add another host** is the row underneath.

**Signing in.** On the Mac the screen's first question is **where the host is**: *This Mac* installs
and starts the full host here — one Docker container with duned, the four harnesses, the bot desktop
and the bot browser, published on loopback, no administrator password — and the same screen creates
the first account from the fields below it. *Another machine* is the address form, with that host's
own `/setup` page as a link. Both end in the same account route.
The sign-in screen asks for the host, a username and a password, offers the hosts this device has
used before, and shows the host's own refusal sentence verbatim. The password is a request body and
nothing else — it is not stored, not logged, and not repeated in the error. On success the session
is stored and the app connects with it.

**An account session is a bearer.** `require_device` checks it with `accounts::authenticate` on the
same routes a device's access token opens, so `HostCredential` presents the token as-is: no
`/v1/token` exchange, no 300-second refresh. It lives **30 days absolute / 7 days idle** (the idle
clock moves on every request, which is why the app does not enforce it locally — it would sign a
working session out). A 401/403 is therefore not "mint again": it is the session being **revoked**
(from the host's device list, or `duned user reset`) or having idled out. The app says so in one
sentence and **signs out**, putting the sign-in screen up with that sentence — it does not 401 on
every screen. A session appears in the host's device list (`GET /v1/account/sessions`); a revoke
there ends this app's access on its next call. A Mac's local-computer channel uses the same session,
labelled with the machine's name, so it is the row you revoke.

**Signing out** calls `POST /v1/account/logout` (best effort — a host that is asleep or a session
already gone must not keep a credential on the device) and then forgets the stored record.

### Devices paired before this change

Removing pairing did **not** sign out a device that was already paired. Its record still holds the
`{device_id, refresh_token}` pair `POST /v1/pair/claim` used to answer, and the host still exchanges
it — this is the one legacy path kept on purpose:

```text
POST /v1/token  {"device_id": …, "refresh_token": …}
  →  {"access_token": …, "ws_ticket": …, "expires_in": 300}
```

- **`access_token`** — 300 seconds, and the only thing an HTTP route accepts (`require_device`).
  `HostCredential` mints one if it has none, refreshes when `expires_in` is within 30 s of running
  out, and on a 401/403 refreshes **once** and retries the same request exactly once.
- **`ws_ticket`** — 30 seconds, single-use, and good for **one socket upgrade** (`/v1/ws`, the local
  computer, and the two voice routes, which consume tickets by contract). It is never an API bearer.

An account session mints the same two values from the same route, with its bearer instead of the
pair body. Nothing mints a new pair any more: `/v1/pair/start`, `/v1/pair/claim` and `/v1/pair/host`
answer **`410 Gone`** with the sentence that names `duned user add`, and `duned pair` refuses the
same way.

If the legacy refresh is refused (401/403), that pair is gone: revoked, rotated, or a host that was
re-initialised. The app says so in one sentence and asks for a username and password — the only door
now. A record from before the credential split that stored a one-use ticket (no `device_id`) is
recognised (`PairingAddress.isLegacyTicketBearer`) and asks for a sign-in instead of dialling it.

## A message to a bot travels over HTTP

A bot is a `harness/binding.json` on the host. Its turn is the daemon's own: the app `POST`s to `/v1/bots/{bot}/messages`, which answers `accepted` in
milliseconds, and the reply arrives on `GET /v1/bots/{bot}/events` as server-sent events — deltas
as the model writes them, then one `message.done`. Stopping it is `POST /v1/bots/{bot}/stop`,
addressed to the bot: the host ends whatever that bot is running, and the app does not need the id
`message.start` announced (the old `POST /v1/bots/{bot}/messages/{turn_id}/cancel` still works for
an older client).

**There is one transport.** Every bot is a binding on the host, every turn is an ACP session the
daemon runs, and the app never switches transports mid-turn — a stream that drops is re-dialled on
the same events route, and a turn that ends clears the working state even if its `message.done` was
on the connection that dropped.

**The host is not a degraded shape.** The daemon answers `GET /v1/health`, `GET /v1/bots`,
`GET /v1/bots/{bot}/messages` and the turn, events and cancel routes itself, so a bot lists, opens,
sends, streams, stops and takes attachments with nothing else installed. Its roster is the binding
list, so every bot the roster names is the daemon's.

**Creating a bot is the host's write.** Add bot posts to
`POST /v1/bots` with the name the sheet normalised, the description as the binding's `persona`, and
the driver and model the new bot will run — the first driver the host reports as installed
(`GET /v1/harness/providers`), with the driver's own model when the app has no preference. A `201`
answers with the bot itself, so the row is in the sidebar the moment the sheet closes: no re-list, no
refresh button, and opening it lands on an empty conversation whose first prompt is the ordinary
`POST /v1/bots/{bot}/messages`. A refusal is the host's own sentence, verbatim — `409` "a bot called
`aria` already exists on this host", `422` a name it will not take or a driver it cannot run — shown
under the fields with the sheet still open. Editing a bot's
description is `PATCH /v1/bots/{bot}` (`persona`); turning it off and on is
`POST /v1/bots/{bot}/state`; deleting it is `DELETE /v1/bots/{bot}`.

**A conversation gets updated by three doors, and a manual refresh is never one of them.** While a
turn runs, `message.delta` frames append to the live bubble as they arrive and `message.done`
replaces it in place with the final row, all on the model the pane observes. When a turn *ends*, the
app asks one question of the host — is your newest row one this pane does not hold? — and re-reads
the open conversation only when the answer is yes, because a stream that was suspended, re-dialling
or never subscribed (the daemon drops publishes with no subscriber) misses the turn entirely. The
same single question is asked when the app returns to the foreground with a bot selected, and by the
roster sweep, which is where the row preview and the notification come from — that asymmetry, list
current and transcript stale, was the report. Two rules keep it cheap and quiet: a read only happens
when the host's stamp is newer than the stamp of the rows on screen, and a second request while one
is in flight is dropped rather than queued. A re-read keeps the reader's place — it never jumps the
transcript to the newest message — so a catch-up is invisible unless it has something to show.

## The conversation's own verbs

A Dunebot host keeps **one endless conversation per bot**, and the daemon serves the whole session
menu from its own store (`docs/CONVERSATIONS.md`):

| Verb | Route | What the app does with it |
| --- | --- | --- |
| New conversation / reset | `POST /v1/bots/{bot}/conversation/reset` | `/new`, `/reset`, the phone's *Reset chat* and the Mac's *Reset conversation…*. The old conversation is **archived**, never deleted; the pane is emptied by re-reading `GET /v1/bots/{bot}/messages`, which pages only the current conversation — so the empty pane arrives without a manual refresh, and the roster row (preview, unread badge) follows in the same sweep. |
| Rename | `PATCH /v1/bots/{bot}/conversation` `{"title": …}` | The Mac's inline field and the phone's name sheet. A rename is never a transcript row: the title lives beside the conversation, so the bot cannot read its own name. The field opens with the host's current name (the roster row carries `title`); an empty field clears it. |
| Archive | `POST /v1/bots/{bot}/conversation/archive` | The panel's and the drawer's *Archive conversation*. The host refuses an empty conversation with `409 empty_conversation` and a sentence, which is what the composer shows. |
| Previous conversations | `GET /v1/bots/{bot}/conversation/archived` | A read-only list: name, message count, first/last said, when it was archived. There is no route that pages an archived conversation, so the row opens its **record** and says where the words are rather than drawing an empty chat. |
| Compact | `POST /v1/bots/{bot}/conversation/compress` | `/compact`, the panel row, the drawer row, the palette command. Every row stays; the summary replaces the *context* the next turn is injected with, so the transcript does not change and the context gauge is cleared. |
| Steer | `POST /v1/bots/{bot}/messages/{turn}/steer` | **Sending while a turn runs is a correction, not a choice**: the composer calls this route itself on a driver whose table says it steers (`GET /v1/providers` → `session_steer`), and `202` means the turn queued it and wrote the row — the app re-reads and the correction appears at the point it was sent. A correction may carry its own picture or file: the host runs it through the same pipeline as the turn's first prompt — `image_blocks` or `text_fallback`, the files granted for `fs_read`, and an `attachments` event with `steer: true`. A driver that cannot steer (or one that answers `501 steer_unsupported` anyway) gets the fallback bar instead: **Cancel and send** — cancel the turn, then send — or **Send after**, with the host's `501` sentence naming the driver. |
| Instructions | `GET`+`PUT` `/v1/bots/{bot}/instructions` | The **Soul and persona** pane, for a bot the host serves: the persona (`binding.json`'s own field, so a save is read on the next turn) as one field and the `soul` document as the other. No toggles — there is no index to turn an entry off in; a document is text the bot follows. The `memory` and `user` documents of the same route are the **Memory** pane's. |
| Skills | `GET`+`POST` `/v1/bots/{bot}/skills`, `PATCH` `/v1/bots/{bot}/skills/{name}` | The **Skills** sheet, and the only thing on it: one row per folder in the bot's own `harness/.claude/skills`, with the line its `SKILL.md` says about itself. A switch sets one aside without deleting it (`SKILL.md` → `SKILL.md.disabled`, the harness's own rule), and **Add skill** writes a new one. |
| MCP servers | `GET`+`POST` `/v1/bots/{bot}/mcp-servers`, `PATCH`+`DELETE` `/v1/bots/{bot}/mcp-servers/{name}` | The **MCP** sheet: the servers the bot's next session is given, a switch for each, **Add server**, and a delete. `env`/`header` values go in and never come back — see *Adding a skill and an MCP server* below. |

**Persona is the binding, soul is a document, memory is two documents.** The Soul and persona pane
writes two stores, and says which route each field uses: the **persona** is
`GET`/`PUT` `/v1/bots/{bot}/instructions` with no name (`binding.json`'s own field, so a save is what
the next turn reads), and the **soul** is `GET`/`PUT` `/v1/bots/{bot}/instructions/soul`
(`bots/{bot}/harness/instructions/soul.md`). **Memory** is the `memory` instruction document
(`/v1/bots/{bot}/instructions/memory`, with `user` beside it), which travels in the session's standing
block (`prompt_delivery`): delivered once with the session's first prompt, and again only when the text
changed or after twelve turns without one. Both are `HostRoute` capabilities (`botSoul`, `botMemory`), and a refusal reaches the sheet verbatim.

**Steering is the composer's default, not a question it asks.** ACP has no steering notification,
so whether a driver queues a second `session/prompt` is a property of the CLI rather than of the
protocol; the host's table (`GET /v1/providers` → `session_steer`) is what the app reads. A message
sent while a turn is running therefore goes in as a correction with no choice drawn: the app calls
the route and shows the answer. Only a driver the table says cannot steer — or one that answers
`501` anyway, the table can be wrong about a CLI — gets the fallback bar, **Cancel and send** or
**Send after**, and the host's sentence naming itself.

## One table for every route

Which route a capability takes is not decided per screen. `docs/APP_ROUTING.md` lists every
capability with its host route and support state; the table itself is `HostRoute` in
`Sources/DuneKit/HostRoute.swift`, and adding a capability there is what makes it routable.

## The model pill, the picker and the token counter

On its own row under the message field, both apps show one pill: the bot's `provider/model`, and beside
it what the conversation has spent. It sits under the field rather than inside it, so it never reads as
part of what you type.

**The picker.** Press the pill and the model sheet opens — the same sheet the bot panel's **Model** row
opens on the Mac, and the drawer's on the phone. On a Dunebot host the list is the *host's*:

- `GET /v1/models?bot=<bot>` answers what the driver can actually run (from the driver's own cached
  model registry, else `opencode models` itself, else its config, else a marked built-in stub), with
  the bot's pin as `current`.
- The list is the host's, and it is the same list on both apps: neither app keeps a fallback of its
  own, so a host that does not answer leaves the sheet saying so in a sentence — where the list
  would be — rather than naming a model nobody sent.
- Choosing one sends `PATCH /v1/bots/<bot> {"model": "provider/model"}`. The host validates the name
  against that catalogue and stores it in the bot's binding, so the **next turn** runs it.
- Both sheets end the model list with **Use a model id**: a field taking `provider/model` or a bare
  id, written through that same `PATCH`. A model the catalogue did not list is accepted when its
  provider is configured, so an id the driver's `models` command has not printed yet is still usable.
- A refusal is the host's own sentence — "`nobody/nothing` names the provider `nobody`, which
  `opencode` does not have a credential or a model entry for …" — shown in the sheet, with the old
  model still the one on the pill. Nothing is cleared by a refused change.
- The pin is read back from the roster (`GET /v1/bots`), not from a second route: the row the bot list
  already fetches carries `model` and `effort`.

**The counter.** Beside the pill, in the same row: `123k/1M` — **used of the model's context window**,
not a running total — and nothing else: the composer shows context used out of the model's window, one
number, with no `+N` turn tail beside it. It reads `0/1M` before the first turn (the numerator is a
measured zero, the denominator is the model's own window from `GET /v1/models`'s `context_window`); the
conversation's lifetime total (`2.0M Tokens`, which this spot used to print) and the last turn's own
tokens are in the tooltip and the accessibility label. `GET /v1/bots/{bot}/usage` answers the pair as
`context: {used, window}`: `used` is the newest turn's `input_tokens + output_tokens`, `window` is the
driver's registry value, `null` when it states none.

- **Both numbers come from the host.** The gauge's numerator rides the `usage` block on the final
  `message.done` frame of its stream (`context_used`, with the window in `context_max`), and
  `GET /v1/bots/<bot>/usage` is the durable copy — `context.used`/`context.window` — that a launch
  (or a second device) reads before any frame arrives.
- **It never pushes the box around.** The count is one line, fixed-width, monospaced digits, and it is
  the right-hand end of the row: a number landing changes the digits and grows the text to the left,
  so the edge the eye tracks never moves.
- **No number is invented.** A driver that states no window sends `null` for it, and the row prints
  the count alone (`123k`) rather than against a guessed `1M`. A host that reports a *measured* zero
  (a fresh conversation, `context.used: 0`) draws `0/1M`: zero is an answer, and drawing it from the first
  paint is what stops the count from appearing out of nowhere when the first turn lands.
- **The page has the same two.** On `/app` the picker is a `<select>` beside the composer (a form post,
  because the page's CSP allows no inline script) and the counter is the same `used/window` pair,
  server-rendered from the same rows with the widget in the tooltip; the turn's `turn_done` frame
  moves the numerator before the reload.

### What the pill names, in each state

The pill is drawn **always**, and it is always a button — a pill that vanishes when the host has not
named a model is a picker nobody can reach, which is exactly what a fresh host used to do. The name it
wears comes from one chain, resolved in `AppModel.loadModelLabel` and printed through
`SessionLine.model`, so no surface can disagree:

| State | The pill reads | Why |
|---|---|---|
| The bot's binding names a model (`GET /v1/bots/{bot}` → `model: "opencode-go/deepseek-v4.1-flash"`) | `opencode-go/deepseek-v4.1-flash` | The binding is the bot's own answer, written by the same route the Model sheet saves through, and the first read `loadModelLabel` makes. |
| No binding model, but the roster row names one | `opencode-go/deepseek-v4.1-flash` | The mirror `configureModel` keeps, so the list and the pill move together. |
| No pin, catalogue names a default (`current: null`, `default: "opencode-go/deepseek-v4.1-flash"`) | `opencode-go/deepseek-v4.1-flash` | A fresh host: nothing is pinned, and the driver's default is the model that will actually answer the next message. |
| No pin and no catalogue answer, but the bot has a driver | `opencode` | The driver is the last thing still true when no model is named. |
| The host named none of the four | `Model` | The door stays, with a plain word on it; the sheet can still be opened and a model chosen. |

The picker follows the same chain: its "current" line prints the *running* model (pin, else default,
else driver) and ticks that entry, so it cannot claim "the host named no model" about a host that named
two. When the catalogue is **non-authoritative** — the host is quoting its built-in stub rather than the
driver's registry — the sheet prints the host's own `note` as a line above the list and still offers
every `option`, because a stub list is a list to choose from, and the host refuses nothing picked from
it (`model_catalogue::check_model`). A pick is the same write in every state:
`PATCH /v1/bots/<bot> {"model": "provider/model"}`.

## Skills, MCP and Library: three sheets, one host

The drawer's **Skills**, **MCP** and **Library** rows each open a sheet, and the host answers each one.
They are three different resources, so they read as three different sheets:

- **Skills** — one list, one route: what the bot's harness loads (`GET /v1/bots/<bot>/skills`), one
  directory per skill under `bots/<bot>/harness/.claude/skills`, with the line its `SKILL.md` says
  about itself. The documents the bot reads (`GET|PUT /v1/bots/<bot>/instructions`) are **not** on
  this sheet: the persona and `soul` are the Soul pane's, `memory` and `user` the Memory pane's.
- **Skills** — two sections, two routes. *Instructions* is what the bot reads on its next turn
  (`GET|PUT /v1/bots/<bot>/instructions`: the persona, then the named documents). *Skills* is what its
  harness loads (`GET /v1/bots/<bot>/skills`): one directory per skill under the directory **that
  harness** reads — `bots/<bot>/harness/.claude/skills` for `opencode`,
  `bots/<bot>/harness/.omp/agent/skills` for `omp` — with the line its `SKILL.md` says about itself.
  - **A switch per skill.** Off does not delete anything: the host renames the marker inside the
    skill's own folder — `SKILL.md` → `SKILL.md.disabled` — which is the harness's own rule for what it
    loads, so a skill that is off is not loaded on the next turn and its text is still there to switch
    back on. `PATCH /v1/bots/<bot>/skills/<name> {"enabled": false}`. The switch is drawn from the
    host's answer, so it moves when the host has accepted and not before, and a refusal prints the
    host's sentence under the list.
  - **Add skill** (the ＋ beside Done). Name, description, and an optional body;
    `POST /v1/bots/<bot>/skills` writes `SKILL.md` (directory 0700, file 0600) with the frontmatter the
    harness reads and answers the path and size it wrote. The name rules are the route's — lowercase
    letters, digits and single hyphens, unique for this bot — and the form keeps no copy of them, so a
    refusal is always the one that governs the file.
- **MCP** — the servers this bot's sessions are given (`GET /v1/bots/<bot>/mcp-servers`), each with a
  switch (`PATCH …/mcp-servers/<name>`). The host keeps them in `bots/<bot>/harness/mcp-servers.json`
  beside the binding and passes only the enabled ones to the agent on ACP `session/new` — the one place
  a session is given its tools. So a change is picked up when the bot's next session opens: immediately
  if nothing is warm, and on the next fresh session otherwise. The sheet says that rather than implying
  a switch reaches into a running turn.
- **Library** — the bot's workspace: the files it can see and open. Read from the host, listed with
  sizes and times, and a tap opens the file. Images preview inline; `.md` and `.markdown` files render
  headings, emphasis, lists, links and code; plain text, JSON, CSV and source stay monospaced. PDFs use
  PDFKit in the native apps and a session-gated inline preview in the browser when the validated file is
  under 24 MB. Other files remain downloadable. Nothing here is a setting; the only write is the file you
  open.

All three dismiss with **Done**, and all three can be swiped down. Both are the sheet's own gesture on
its content, not a band laid over the navigation bar — a band over the top 44 pt is a band over Done,
and that is exactly how the button went dead on these three sheets in 0.1.715.

## Routines: the host runs them itself

A routine is a prompt fired at a bot on a schedule. A Dunebot host owns that scheduler
(`duned/src/routines_host.rs`), so on a host-served bot the sheet is not a translation of anything: it
reads and writes one private roster, `routines.json` under `$DUNE_HOME` (0600, written to a temporary
file and renamed into place, so a crash mid-write cannot leave half a list).

- **The ＋** is on both sheets — the phone's Routines sheet and the Mac's Routines panel — and opens
  **New Routine**: a name (optional; the schedule stands in for it when it is blank), the prompt, the
  schedule, and the timezone. It is drawn wherever the host can create one, which is every host.
- **The Jobs hub** gathers every bot's routines on both platforms (More → Jobs, and Settings →
  Scheduled jobs on the phone): Needs attention, Scheduled, Paused and Completed groups, each job's
  last 20 runs and last error, with Run now, Pause/Resume and Delete.
- **Run now** is a row action (long-press on the phone, right-click on the Mac). It fires one turn at
  the bot immediately, on the same path the scheduler uses, and the outcome lands back in the row:
  `POST /v1/routines/<id>/run` answers `202` and the result appears in `last_result`. One run at a
  time per routine — a second press while that routine is firing answers `409` with a sentence. A
  bot that is already answering a turn does **not** refuse the press: the fire is queued for when
  that turn ends (up to 30 minutes) and the answer is `202 accepted_queued` with the window.
- **Delete** is a row action behind a confirm ("will never fire again. This cannot be undone"). The
  row leaves only when the host said yes: an unknown id is a `404`, so a refused delete never takes a
  schedule that still fires off the screen.
- **Pause and resume** are the row's switch — `PATCH /v1/routines/<id> {"enabled": false}` — the same
  two verbs it always had.
- **The row itself** is the host's answer: name, schedule, timezone, `next_run_at`, and
  `last_run_at` / `last_status` / `last_error` phrased as "Ran 3h ago" or "Failed — …". A paused row
  says *Paused*; a one-shot that has run says *Finished*. The prompt never rides the wire: it is the
  bot's own instruction, and no list row carries it.
- **Routine prompts stay off the transcript.** A fired routine's prompt is stored with the hidden
  `routine` row kind and left out of transcript pages, previews and search, while context injection
  and compaction still read it. Rows stored as chat before this change still show until they age out.

**The schedules a host reads** (`duned/src/routines_schedule.rs`). Four forms, and every one the New
Routine form can build is one of them:

| Written | Means |
| --- | --- |
| `every 15 minutes` | also `every 2h`, `every 1 hour`, `every 90 mins`, `every 15m` — from 1 minute to 1 week |
| `daily at 09:00` | also `daily at 9:00:30`; the wall time in the routine's timezone |
| `0 9 * * *` | five-field cron: `*`, a number, a list `1,15`, a range `9-17`, a step `*/5`; day-of-month and day-of-week follow cron's own rule (either matches when both are restricted) |
| `2026-12-01T09:00:00` | one timestamp — fires once, then reads *Finished*. A `Z` or `±HH:MM` on the stamp wins over the routine's timezone |

Anything else is refused **at create time** with one sentence that names the forms — never a stored
routine that quietly never fires. A one-shot whose moment has already passed is refused too ("that
one-shot time has already passed"), rather than born finished. A timezone is the host's own zone,
`UTC`, a fixed offset like `+02:00`, or a named IANA zone such as `Europe/Berlin`. A named zone is
resolved against the host's real timezone database (`/usr/share/zoneinfo`), so its DST transitions
are honoured: `0 9` in Berlin is `08:00Z` in December and `07:00Z` in July. A name the database does
not carry is refused **naming it** at create time (and, if it arrives some other way, is disabled and
surfaced on the row as `zone_ok: false` with the sentence in `zone_note`) — never run as UTC.

**A routine fires with nobody watching.** The turn is headless: no owner channel is attached, so an
approval-shaped request from the agent is answered at once with the narrowest allow it offered —
the harness's own rule for a run nobody is sitting in front of — rather than waiting for an app that
will never answer. That is also why a routine must be a prompt: there is nobody to pick a card, hand
over a secret or approve a command mid-turn. A bot that is disabled is a refusal recorded in the row.
A bot that is already answering a turn is **not** a refusal: the fire is queued for when that turn
ends, inside a 30-minute window, and then runs once with `late: true` and the delay it waited. If
the turn outlasts the window the fire is recorded as `skipped` with the reason and a sentence — the
window is never quietly handed to tomorrow as though it had run.

**What runs when the host was off.** The scheduler keeps no history it has to replay: each routine
carries `last_run_at`, and the next window is computed from it. So a window that passed while the
host was down is *overdue*, and the first evaluation after boot fires it once and records the run
with `late: true` — "Ran 2h ago (late)", which is the honest version of catching up. Two windows
missed is still one catch-up run, not two: `every` schedules re-base on the last run, daily and cron
schedules advance past the window that has gone, and a one-shot that ran at all is finished even when
it ran late. A bot that is disabled, or already answering a turn, is skipped for that tick with the
reason stored in `last_result` rather than a turn stacked on top of the one in flight.

**The roster is the host's.** The app calls `GET|POST /v1/routines` (and `PATCH`/`DELETE`
`/v1/routines/{id}`, `POST /v1/routines/{id}/run`); there is no second route to fall back to, and
every refusal is the host's own answer and travels unchanged.

## Adding a skill and an MCP server

Both sheets can be **added to**, from both apps, through the same two routes and the same shared
client functions. Nothing is invented on the device: the host writes the file, validates the name,
and answers the row it wrote — or a sentence saying why it did not.

### A skill

`POST /v1/bots/<bot>/skills` with `{"name", "description"?, "body"?}` writes
`bots/<bot>/harness/.claude/skills/<name>/SKILL.md` (directory 0700, file 0600) with the frontmatter
the harness reads, and answers `201 {bot, skill: {name, description, enabled}, path, bytes}`. The
`path` is relative to the bot's home (`.claude/skills/<name>/SKILL.md`), so a sheet can say what it
wrote without the host's own paths.

- **The name rules are the route's**: lowercase letters, digits and single hyphens, starting and
  ending with one of them, unique for this bot. A bad name is `422` with the rule in a sentence; a
  name already taken is `409` with *"a skill called `<name>` already exists for `<bot>`"*.
- **The Mac checks as you type.** Its form prints `SkillNameRule.refusal` — the same words the host
  uses (`duned/src/bot_skills.rs`, `name_refusal`) — so a name that cannot work is refused before the
  round trip instead of after four fields are filled in. The route is still the authority: whatever it
  answers is printed verbatim.
- **The row that lands is on**, because a skill just added back is one the owner asked for, and it is
  drawn by the same list the host answered (`enabled: true`).

### An MCP server

`POST /v1/bots/<bot>/mcp-servers` takes one of two shapes, and exactly the fields its transport has:

```jsonc
// a program this host runs
{"name": "files", "transport": "stdio",
 "command": "npx", "args": ["-y", "server-filesystem"],
 "env": {"TOKEN": "…"}}

// an address this host calls
{"name": "github", "transport": "http",
 "url": "https://mcp.example.com/mcp",
 "headers": {"Authorization": "Bearer …"}}
```

It answers `201 {bot, server: {name, transport, enabled, url?|command?, env_keys?|header_keys?}}`
with the server **on**, in `bots/<bot>/harness/mcp-servers.json` (0600) beside the binding — the same
file the turn reads, so a server added here is in the array the next session is given on ACP
`session/new`. `DELETE /v1/bots/<bot>/mcp-servers/<name>` removes one (the switch is *off*; the delete
is *gone*) and answers `200 {bot, deleted, count}`; a name the host does not hold is `404` with a
sentence. `PATCH` still switches one on or off.

The refusals are sentences, and each says which field is wrong:

| Answer | When |
| --- | --- |
| `422` *"an MCP server needs a name"* / *"`x` is not an MCP server name: use lowercase letters, digits and hyphens…"* | the name is empty, too long, or not lowercase-hyphenated |
| `409` *"an MCP server called `x` already exists for `<bot>`"* | the name is taken (case does not matter) |
| `422` *"a stdio server needs `command`…"*, *"a stdio server runs a `command`; it cannot also have a `url`…"* | a stdio entry with no command, or with a url |
| `422` *"an http server needs `url`…"*, *"…it cannot also have a `command`"*, *"`args` belong to a stdio server's `command`"*, *"`env` is for a stdio server…"* | an http entry carrying the other transport's fields |
| `422` *"an http server's `url` starts with `http://` or `https://`"* | the address is not an address |
| `422` *"`TOKEN` is longer than 8192 bytes…"*, *"`Bad Key` is not an `env` key…"* | a credential row the host will not store |
| `404` *"there is no MCP server called `x` for `<bot>`"* | a delete (or a switch) for a name that is not there |

**`env` and `header` values are write-only.** They go in with the request; the file keeps them at
0600; no answer ever contains one — not the create, not the list, not the switch, not the delete, and
not a refusal, which names the *key* and the rule instead. What an answer carries is the key names
(`env_keys`, `header_keys`), so a row reads *"1 key set: TOKEN"*. Nothing on either app holds a value
after the save, because the host never sends one back — the one place a value is reproduced is the
ACP entry handed to the bot's own child process, the consumer that needs it (`docs/SECURITY.md`).

### One shape, two shells

| Where | What it is |
| --- | --- |
| `BotEventsClient.mcpServersURL` / `mcpServerURL` / `createMCPServer` / `deleteMCPServer` (`Sources/DuneKit`) | the URL, the verb and the decode — the only place an MCP path is built |
| `MCPServerDraft` (`Sources/DuneKit`) | the request body, from a transport, a command and its arguments, or a URL. A blank key/value row is not an entry |
| `AppModel.addSkill` / `setSkill` / `addMCPServer` / `setMCPServer` / `deleteMCPServer` (`Sources/DuneAppKit`) | the shared write, each guarded by `HostRoute.skillsManage == .host` |
| The phone's *Add skill* ＋, the Mac's *Add skill*, and *Add server* on both | forms that fill the draft and call the model; neither builds a path or a body |

So the phone and the Mac add the same entry, and a change to the rule, the body or the route is one
edit in one file. The **＋** on the phone and the button on the Mac appear whenever `skillsManage`
is a host route, which is every bot this host serves.

## The bell, and what is waiting

The top row of the bot list holds the bell and the ＋; the Mac also has the provider-usage gauge
between them. The bell wears a dot, not a number, when any bot has replies this device has not read:
*something is waiting* is what the dot says, and the list behind it is where the names and counts live.

- **One row per bot that spoke**, most waiting first, each with the bot's picture, its name, how many
  replies are waiting, and the first line of its newest message. A bot with nothing waiting is not a
  row.
- **Opening a row is reading it.** Picking a bot from the list opens that conversation and clears its
  badge through the same call the bot's own dot uses, so the count, the dot and the list cannot
  disagree.
- **The phone has the same bell**, in the top bar beside the ＋, in a sheet sized to the rows it holds;
  the Mac draws it in a popover, from the bell or from ⇧⌘N.
- **The bars sit at the edges.** On the Mac, Settings and the More hub sit bottom left, a waiting
  update, search and the sidebar toggle bottom right, and the list fades into both ends over the
  same 26 points so no edge cuts a row. On the phone, search, the bell and the ＋ stay in the top
  bar while a floating bottom pill holds **Usage**, **Settings** and **More** within thumb reach.

## The usage pane

Between the bell and the ＋ is a gauge. It opens what each provider has left to spend, read by the
host from the providers themselves (`GET /v1/providers/usage`, `duned/src/provider_usage.rs`):

- **Codex** — its rolling five-hour window and its weekly window, from the `rate_limits` snapshot the
  newest session on this host wrote. No network call, and `as of HH:MM` says how old the snapshot is.
- **opencode** — its daily, weekly and monthly budgets, from the usage route the opencode server
  answers for this host's own login. The host starts a short-lived server for the question and caches
  the answer for a minute.
- **A ring per window**, its percentage left and `resets in …`; the ring turns from the accent to
  warning to danger as a window runs out. A provider that cannot report is a card with the host's
  sentence — "not signed in to a plan that has them", "no codex session yet" — never a zero drawn as
  if it were measured.
- **Nothing is asked until the pane opens**, and the small refresh button asks again. There is no
  timer: the numbers are a report, not a gauge to watch.

Both apps draw this pane: the Mac from its sidebar gauge, the phone from the **Usage** button in its
floating bottom pill. Separate from provider budgets, the **More hub's Usage page** reports the host's
own `turn_usage` totals — 7, 30 or 90 days of tokens, cost and turns, a daily bar chart, and
per-model and per-bot totals (`GET /v1/usage`).

## The More hub

**More** is a searchable tile grid that is the front door to the host's own pages, on both platforms
(phone: the floating bottom pill; Mac: the sidebar's bottom bar):

- **Jobs** — every bot's routines in one hub, grouped Needs attention, Scheduled, Paused and
  Completed, each with its last 20 runs, last error, and Run now / Pause / Resume / Delete.
- **Usage** — 7/30/90-day tokens, cost and turns with a daily bar chart plus per-model and per-bot
  totals from `turn_usage`.
- **Status** — host health, version, bot/routine/open-task counts and the newest audit records.
- **Tasks** — a host-synced to-do list: add, tick and delete from either device.
- **Artifacts** — a gallery of files from every bot's workspace (up to 150, newest first) with
  per-device pins.
- **Settings** — the app's own settings, one press away.

Artifacts you pin appear as a shelf of live tiles at the top of the hub; with nothing pinned, the
four newest artifacts show instead. Pins are stored per device.

## Updating from the app

One checker, `Sources/DuneAppKit/Updates/UpdateChecker.swift`, runs in both apps against the published
feed: `https://github.com/macblizzard/dunebot-releases/releases/latest/download/altstore.json`, with
`.../mac.json` as the fallback (the dedicated app release feed). It checks **at every launch, on every return to the foreground, and every six hours
while the app is open**.

- **The phone tells you without being asked.** When the feed offers a newer version, a row appears
  above the bot list and stays until you act on it. Press it and the IPA's published URL opens in
  Safari, which hands it to AltStore/SideStore; nothing installs itself.
- **The Mac tells you the same way.** A **↓** glyph appears on the bot panel's floor bar, immediately
  left of search; pressing it opens the disk image's published URL. *Check for Updates…* (menu bar,
  ⌘K, Settings → About) runs the same check, so the row and the glyph cannot disagree.
- **Nothing about the notification is stored.** Both are drawn from the feed answer and re-derived by
  every check, so a relaunch shows them again. A "Not now" hides the *sheet*, never the row.
- **Sparkle's Mac feed is published with the app release.** `SUFeedURL` points to the `appcast.xml`
  asset on `dunebot-releases`; the appcast is signed when the release is published. Sparkle handles
  in-place updates, while the app's own checker reports available builds and opens the published
  download URL.
- **A check that fails still says why.** Settings → About prints the outcome — *Up to date · build 848*,
  *Could not check · build 848*, or that a newer build cannot be installed here — and every attempt
  writes one line to the `update` log naming the URL, the transport state and the offer.

## Search

One filter, `AppSearch` in `Sources/DuneAppKit/AppSearch.swift`, behind the field on both apps: the
Mac's bot panel and the phone's list and conversation picker. It matches as you type, **case- and
accent-insensitively** (folded through `ConversationSearch`, so `cafe` finds `café`): a **bot** by
display name, id and the last message drawn on its row; a **group chat** by name, who spoke last and
its last line; a **conversation** in the picker by title and preview. A phrase that matches nothing
says `Nothing matches “…”` — and stays quiet while the host's transcript search is still answering,
so a slow answer is never reported as an empty one.

## Find in a conversation

**Find** searches the open conversation with one shared matcher, `ConversationSearch` in
`Sources/DuneKit`: case-, diacritic- and width-insensitive substring matching over the rendered row
text, including the live streaming turn, returning rows in transcript order. It opens from ⌘F (or
the Conversation menu and ⌘K palette) on the Mac and from the magnifier in the phone's chat header.
The match count is announced as `1 of N` or `No matches`, Enter or the chevrons step through matches,
and every matching row carries a faint highlight, not only the selected one.

- **Scope is the loaded history.** When the host holds older messages, **Search earlier** (Mac) or
  **Search earlier messages** (phone) loads the next older page and keeps the query running.
- **A match inside a folded tool run opens it.** The phone expands the run and scrolls to the actual
  inner row, instead of landing on nothing.
- **Quote a message.** The Mac's message menu has **Quote**, which puts the message in the composer;
  on the phone, selecting part of a reply offers **Quote** for just the selected words.

## Messages waiting behind a turn

When a message is sent while a turn is running and the driver answers that it queued it, the host
holds the message and the phone shows the waiting rows above the composer as a **Queued** strip,
numbered in order (`#1`, `#2`, …):

- **Edit** puts the words back in the draft and removes the queued copy.
- **Send now** promotes the message and stops the current turn
  (`POST /v1/bots/{bot}/queue/{row}/send-now`) so it fires next.
- **Delete** cancels it before the model sees it (`DELETE /v1/bots/{bot}/queue/{row}`).

Stored transcripts carry each queued row's position (`queued`), so the order survives a reload.

## Share chat and Share to Dunebot

- **Share chat** — the phone's chat drawer has a Share chat row that opens an export sheet for
  **Markdown**, **HTML** or **JSON**, with a preview and the system share sheet. The export is
  generated from the loaded transcript into a temporary file on the device.
- **Share to Dunebot** — the iOS Share extension accepts text or a link from another app and opens
  Dunebot with it staged in the composer of the last-open chat (no App Group or credentials in the
  extension).

## Shortcuts and Siri

The iPhone app publishes four actions to the Shortcuts app and to Siri, with no setup beyond having
the app installed:

- **List Bots** returns the names on the connected host.
- **Open a Bot** pushes that bot's conversation.
- **Send a Message** posts one turn and returns its turn id. The reply arrives in Dunebot — a banner,
  or the open chat — never in the shortcut's result, because a turn can run for hours and a Shortcuts
  action gets seconds.
- **Talk to a Bot** opens the conversation and starts the hands-free voice loop: it listens, speaks
  the answer, and listens again. This is the shortest path from "Hey Siri, talk to Aria in Dunebot"
  to a spoken conversation.

The bot parameter accepts a name typed in the Shortcuts editor or spoken to Siri; the picker is the
same roster `GET /v1/bots` lists, cached so an unreachable host does not disable the action. The
actions use whichever host the app last had open.

Two limits are deliberate:

- **A locked phone cannot read the pairing.** The refresh token is in the Keychain as
  `WhenUnlockedThisDeviceOnly`, so Siri invoked before the first unlock cannot reach the host and the
  action says to open Dunebot. The hands-free loop itself needs the app in front for the microphone,
  so **Talk** also unlocks the phone first.
- **The macOS app does not publish these actions yet.** Its window has no intent provider or
  `dunebot://` handler to route an ask into, so the four actions are iPhone-only for now.

## Voice, and where its keys live

Hands-free conversation is two host routes — `/v1/voice/transcribe` and `/v1/voice/synthesize` — each
paid for with a fresh single-use `ws_ticket`. The providers are **the host's**: the daemon holds the
keys and calls Groq, ElevenLabs, OpenAI or Gemini, so a phone or a Mac never carries a key and never
talks to a provider itself.

Settings → Chat → **Voice** — the same section in both apps — sets which provider hears, which
speaks, and takes the keys:

- **Hears** — Groq, OpenAI or Gemini. Groq and OpenAI share the multipart `/audio/transcriptions`
  dialect; Gemini takes the recording inline and answers with text.
- **Speaks** — ElevenLabs, OpenAI or Gemini. ElevenLabs and OpenAI answer `audio/mpeg`; Gemini
  answers raw PCM, which the host wraps as `audio/wav` before either app hands it to `AVAudioPlayer`.
- **The voice** — whichever provider speaks offers a picker under it. `GET /v1/settings/voice/voices`
  lists ElevenLabs' account voices (fetched with the stored key) and the fixed OpenAI and Gemini
  catalogues; the choice is written to that provider's own variable (`DUNE_VOICE_ID`,
  `DUNE_VOICE_OPENAI_VOICE`, `DUNE_VOICE_GEMINI_VOICE`), so switching provider does not erase it.
  A host that cannot list the voices draws no picker rather than an empty one.
- **Read aloud uses that voice.** The speaker on a message asks `/v1/voice/synthesize`, which speaks
  with the configured provider and voice; the system synthesizer is the fallback for a host with no
  TTS key or one that cannot be reached. A message past 4 000 characters is split at paragraph or
  sentence boundaries and requested a chunk at a time.
- **The field starts empty on every visit.** `GET /v1/settings/voice` answers *configured* and never
  the value, so nothing seeds the field and a screen cannot leak what the host already holds. The
  typed key is cleared the moment the host accepts it, and **Save** only exists while there is
  something to save — an empty field cannot wipe a stored key.
- **The write is the host's own `.env`** (`$DUNE_HOME/.env`, `0600`). Only the lines for the keys and
  the two provider names change; comments and unrelated assignments stay exactly as they were, and
  the file is written through a temp file and a rename. The daemon reloads its cached configuration
  in the same request, so a new key works on the next sentence with no host restart.
- **`gpt-live` is not this route.** OpenAI's realtime API is a full-duplex WebSocket carrying audio
  both ways; this relay takes one recording and returns one clip. An OpenAI key here drives
  `gpt-4o-mini-transcribe` and `gpt-4o-mini-tts`, and the pane says "speech to text and text to
  speech" rather than offering a live mode it cannot serve.
- A host that predates the route answers 404 and the pane says to update the host, instead of drawing
  fields that would do nothing.

## Desktop pets

On the Mac a bot can put its own picture on your desktop: no frame, no window background, just the icon
on your wallpaper, moving and blinking on its own. Click it for a frosted balloon — type, press Return,
read the answer, Copy it. It wears a badge when a reply lands while Dunebot is minimised, drags anywhere
and stays there per screen, and right-click → **Close pet** switches it off. Off by default, one switch
per bot in that bot's settings. A pet is the bot's picture — or, once the bot has a face of its own (below), that face
in whatever state the bot is in.

[`docs/PETS.md`](PETS.md) is the reader's page: what a pet is, the switch, the balloon and a
troubleshooting table. [`docs/DESKTOP-PETS.md`](DESKTOP-PETS.md) is the design it was built from.

## A bot's own face

A bot can wear a face it draws instead of a picture you chose. Open that bot's settings and its
**Avatar** tab — the same editor on the Mac and the phone — and the top of it is a live preview of the
draft, drawn in the state the bot is actually in.

- **Twelve shapes to start from:** a blob, a box, a mug, a sprout, a cat, an egg, a bottle, a star, a
  droplet, an hourglass, an open book and a mushroom. Each is a solid silhouette with two eyes, chosen
  so the face still reads at the size of a row in the bot list. **Random** rolls a shape, a material and
  a colour together when you would rather meet one than pick one.
- **Paste a definition.** The JSON box takes an avatar in the
  [open-bot-avatar](https://github.com/DominikScholz/open-bot-avatar) v1 format — Dominik Scholz's
  MIT-licensed spec and renderer, which is where these shapes and the eye placement come from. A
  definition that does not validate is refused with its own reasons listed, and the bot keeps the face
  it had.
- **Nudge it by hand:** the colour, and the eyes' position, spacing and scale. Those edit the same
  definition the preview draws, so what you see is what gets saved.
- **Four materials.** **Solid** is the flat body it has always been. **Glass** is lit: the page behind
  it shows through, the body adds its own colour on top, and a soft glow rides the rim. **Matte** takes
  the shine away — felt or unglazed clay, dark soft edges and a faint grain. **Metal** puts one hard horizon line
  across the body with a narrow bright rim and no halo. What gets drawn follows the size: a row in the
  bot list carries the ramp, the rim and the contact band, the pet adds the streak and a glow kept
  inside its window, the editor's preview adds the eye's catchlight. The eight states tint the rim, and
  **Blocked** calms the colour instead of turning it red.
  Glass is a window rather than a painting now: the surface the avatar sits on shows through the body,
  and the body answers with its own colour — none over a light page, the material's full colour over a
  dark one — so a face never collapses into the pane behind it. The glow is measured from the body's own
  outline rather than from its pixels, so it fades in one smooth ramp instead of stepping into bands,
  and over a dark surface the face is lit a little from inside to keep its depth. What it does not do
  yet is bend the page behind it — that work is parked, and no shipped build refracts anything.
- **It moves like the picture faces.** A drawn face uses the same idle motion and the same pose for
  the state it is in, so choosing one does not make a bot go still.
- **One place to pick a face.** This tab is the only chooser: the old *Choose bot icon* control is
  gone from the Mac's About tab and the phone's identity section.
- **Save** stores the face. **Reset** deletes it, and the bot goes back to the picture or the
  shape-and-palette face it wore before.

The face is decoration and is allowed to be nothing else: this tab can write an avatar document and
cannot touch the bot's config or its soul. It draws in the bot list's row, in the chat header, and — on
the Mac — as the desktop pet.

## The eight words a bot wears

A bot is described with the same eight words everywhere now, from one table rather than three
vocabularies: **Idle**, **Thinking**, **Reading**, **Working**, **Using the computer**,
**Waiting for you**, **Blocked**, **Done**. The bot list's badge, the pet's own label, the chat header
and the iPhone's Live Activity all read that one word, so a row cannot say *Working* while the face says
something else — and the old three words (Working, Needs you, Finished) are gone.

- **Reading** is a tool that reads something: a file, a page, the transcript, a skill. **Using the
  computer** is a tool that drives a machine — the shared computer, a browser, a shell — and is the
  longest label anything here has to fit.
- **Working** is everything else a tool does, writing included, and it is also what a bot that is
  composing its answer shows.
- **Waiting for you** is a turn paused on you: a question, an approval, a take-over. **Blocked** is a
  run the host reported failed.
- **Done** is a finished turn, held for a few seconds before the face falls back to **Idle**. A
  background run is **Idle** on purpose — helper work should not look like a conversation.
- **No state wears a mark, and no state is smaller than another.** Every state is drawn at the one
  resting size with the one pair of eyes; a state says what it is doing with its own motion. **Blocked**
  used to give its body over to an exclamation mark and draw no eyes beside it — which made the one
  state a person most needs to notice the one that stopped looking like the bot. It now stops stiller
  than anything else and looks straight back, with a slow, deep pulse in the body, and keeps its face.
  **Waiting for you** leans aside and glances at what it waits on, with a slower blink and breathe than
  **Idle**. **Thinking** leans and looks up and away. **Done** turns once with its ribbons, at **Idle**'s
  size and with **Idle**'s eyes.

## The bot list's row menu

On the Mac, a row's **⋯** menu appears on hover, on selection and from the keyboard, and reserves no
space when it is hidden — a long bot name gets the width instead. Hovering a row also wakes its
avatar for a small hop, so a list of bots reads as alive before you open any of them. On the phone
the row has no ⋯ button: long-press (or a swipe) opens the same menu — Bot Settings, sessions,
category, previous conversations, pin and hide — and category headings use a long-press Move Up /
Move Down instead of a menu.

## Settings: a sidebar, not a tab strip

**Agent runtimes** is a row per harness, and the row says what that harness really reads: `opencode` gets a
key form and its `auth.json`; `omp` gets its agent directory, the `models.yml` and `agent.db` paths with
*whether they exist*, the provider variables with *whether they are set*, and the login command to run —
no form, because the daemon does not write that store.

Settings, opened with ⌘, is a vertical sidebar of sections with icons, in four groups — **Host**
(Connection, Agent runtimes, Integrations, Computer, Desktop), **Conversations** (Chat, Bots,
Approvals), **Account** (Vault, Appearance, Notifications, Caching, Jobs) and **This Mac**
(Shortcuts, About). The selected row carries the brand accent; the sidebar scrolls and the window
resizes, so no pane is ever pushed behind an overflow chevron the way the old thirteen-tab bar did.
The phone's Settings is a grouped task index headed by the current host and its connection pill:
**Host** (Connection & saved hosts, Agent runtime sign-ins, Integrations, Secrets vault, Paired
devices), **Conversations** (Chat, Voice, Bots & backup, Approvals, Scheduled jobs), **Account**
(Appearance, Notifications, Storage & cache) and **This phone** (Diagnostics, Updates, About). Each
destination loads its data when opened rather than on the root, and the same destinations stay one
press away. Nothing moved out of Settings.

## Settings: agent runtime sign-ins

**Agent runtimes** is one table: a `STATUS · RUNTIME · LOGIN · ACTIONS` header over a hairline, one row per
harness — **OpenCode**, **OhMyPi** and **Codex** — with its version and transport under the name and,
where the harness cannot take a login from an app, the reason under that; the harness's **true login
state** in a column of its own; **Sign in** when there is no login, **Continue** and **Cancel** while
one waits, and **Replace** with a red **Remove** when one exists; and the one-login-per-harness note
in a footer below the last row. The pane insets its whole table by the settings window's own 20 pt,
scrolls when the window is short, and rows are tall enough that no divider touches their text. The
phone's **Settings → Agent runtimes** draws the same three rows and the same verbs.

The LOGIN column is the state, not a mask: **Not signed in**, **Waiting for you** — with the URL or
the one-time code and a **Copy** button beside it — or **Signed in as** the account the host named.
While any row is waiting, both apps poll the host every two seconds, so approving the login in a
browser flips the row to *Signed in as …* on its own; there is no refresh button and no sheet to
reopen.

## Choosing a harness, and signing each one in

### The harness is the bot's choice

Three harnesses, and which one a bot runs is a fact about the bot:

* **Add bot** (Mac and phone) carries a **Harness** picker under the description: OpenCode, OhMyPi,
  Codex. The list is the host's (`GET /v1/providers`), not a list the app keeps.
* A bot's **settings** carry the same picker — the Mac's bot sheet and the phone's bot settings both
  have a **Harness** section, and choosing one writes `PATCH /v1/bots/{bot}` with `harness`. The
  conversation is kept; the **Model** sheet then lists that harness's own models, grouped by provider
  as before, because it asks the host for the bot's catalogue (`GET /v1/models?bot=`), which is the
  binding's answer.

Two states are drawn plainly on each row, because they mean different things:

* **not signed in — Sign in in Agent runtimes** — the harness is installed and **selectable**. A bot may
  be given a harness that has never been signed in; the app says where to fix it rather than greying
  the row out and leaving the owner to guess.
* **not installed on this host** — the row is **disabled** with that reason, because a bot bound to a
  CLI the host cannot run would fail every turn.

### Signing in, one harness at a time

A login belongs to the **host**, not to a bot: one login per harness serves every bot that runs it.
**Sign in** (or **Replace**) on an Agent runtimes row opens one sheet, and the host's own `login.setup.kind`
decides what it asks for:

* **Codex — a ChatGPT sign-in.** **Start sign-in** asks the host, which answers a URL and a one-time
  code. Both are shown with a **Copy** button; enter the code on that page and the sheet polls the
  login's status until the host reports it ready, then flips to **Signed in as …** with no refresh.
  Closing the sheet while it waits cancels the flow on the host.
* **OpenCode and OhMyPi — a provider and a key.** The sheet lists the providers that driver knows
  (one that already holds a key says *key stored*), takes another id by hand, and one **masked**
  field for the key. **Save** writes `PUT /v1/providers/{id}/providers/{provider}`, which is
  write-only: the field is emptied the moment it is sent, the key never appears in a log, a tooltip, an
  error or a label, and the only thing that comes back is the host's mask, echoed once as
  `provider · ••••abcd`.
* **A harness with no app login** — a config-file harness — draws no form at all and says to
  configure it with its own CLI on the host, instead of offering a field that would go nowhere.

A refusal is the host's own sentence, verbatim: a wrong key, a provider the driver does not know, or
a host too old for these routes (**update it, or run `duned auth set` on the host**). Nothing in
either app can show a key, and nothing composes a mask of its own.

## Keyboard shortcuts

Settings → **Shortcuts** (Mac) is one list of every keyboard action in the app, under four headings —
**Navigation**, **Conversation**, **Message** and **Window** — and the menu bar, the ⌘K palette's hints
and this pane all read the same table, so they cannot disagree about what a key does. Any row can be
re-recorded: press its field, then the combination you want (Escape cancels, ⌫ clears the row), and the
row's ↺ puts the shipped key back; **Restore Defaults** does that for every row at once. A combination
another action already owns is refused with the name of the action that has it, and macOS's own ⌘Q,
⌘W and ⌘, cannot be taken at all. A change applies immediately — the menus follow without a relaunch.
Three verb families arrived with the pane and had only buttons before: **Copy / Edit / Delete Last
Message** (⇧⌘C, ⌥⌘E, ⌘⌫), **Next / Previous Bot** (⌥⌘↓, ⌥⌘↑) and **Refresh Conversation** (⌘R).
The pane is Mac-only: a phone has no hardware keyboard to bind, so it has no such screen.

## Acting on a message

The per-message **⋯** is gone. On the Mac, right-click (or ctrl-click) anywhere on the row, or use the
menu bar's **Message Actions…** (**⌘⇧M**), which opens the same menu for the row the keyboard is on;
on the phone, long-press the message. A message row is a tab stop in between: the keyboard reaches it,
and the focused row shows a quiet hairline instead of a focus ring.

## Reactions — one emoji, both devices

A reaction is kept by the host now, not by the device that made it: one emoji per message, stored
against the host, the bot and the session, so a reaction on one device appears on the other while the
conversation is open. With no host to ask, both apps keep using their local copy; drafts and pins never
left the device.

## Pictures in a message

Tapping an image in a reply opens it with every other image attached to that same message: the viewer
opens on the one you tapped and pages to its neighbours.

- **iPhone/iPad:** swipe sideways to turn the page; the bar carries a counter (`2 of 5`) naming your
  place. Swipe the picture down to put it away.
- **Mac:** ← and → turn the page, or click the chevrons beside the counter.

Each picture still pinches to zoom, and the page turns only on a sideways drag — the pull-down that
closes the viewer is deliberately not also a page turn.

## Blocks: an answer, drawn

A reply can be a list of **blocks** instead of a paragraph — four numbers at the top, a chart of the
same numbers, a table underneath — and every surface draws them itself rather than showing you the
bot's arrangement of text. The card is `card.v1` of kind `blocks`: the bot writes
`cards/<id>.json`, the reply carries `::card{id="…" kind="blocks" file="cards/….json"}` on a line of
its own, and the surface resolves it through `GET /v1/cards/{id}`. The host validates the document on
arrival (`docs/BLOCKS.md` is the contract), so a type nobody draws, a number that is a string, HTML in
a text field or a title over 200 characters is refused with **one sentence naming the block and the
rule** — `block 3 has type "chartt", which this host does not draw (…)` — and the reply keeps its
prose.

- **Mac and iPhone** draw every type with their own widgets, one implementation shared by both apps,
  and fall back to readable text for a type a build does not know: never a blank space, never a crash.
- **The web page** (`/app`) draws the same list with SVG and CSS in `blocks.js`, no build step. It
  fetches the card from `GET /app/bots/{bot}/cards/{id}` — the same validated document behind the
  page's own session — because a browser has a cookie, not a device ticket. No bot-supplied string is
  ever parsed as markup: text goes through `textContent` and the CSP admits nothing but this origin
  (and an `https` picture, which is the only kind a block may name).
- **Blocks that act** — `actions`, `tiles` and `form` send: a press posts the message the block names,
  through the same path the composer uses. `checklist` ticks in place (the tick is the reader's, not
  the bot's). On a read-only surface they draw as text.
- **The numbers are the bot's evidence, not its arithmetic.** A block says what a tool returned or
  what you said; `calculator` and `simulate` are the exception, and they evaluate a closed formula
  grammar on the device so you can move a slider and read the answer.
- The bundled `agent-blocks` skill teaches a bot when to reach for a block list, and ships with the
  host like every other capability — see **Skills** above for where it appears.
## Cards and blocks in a reply

A bot's reply can carry a drawing as well as prose: the marker line stays in the message, the app
fetches the document it names from the host and draws it under the text.

- **A card** is a question or a receipt — an approval, a task with its status, a draft email you edit
  and send, an infographic of a place or a product (`Sources/DuneCards/CardView.swift`).
- **A card choice is silent.** Answering an approval card sends its action text as a hidden prompt:
  the bot acts on it, the card shows its resolved tick, and no device draws an `APPROVE c-…` bubble —
  not immediately, not after a reload, and not on another device. The host stores that row with a
  hidden `card` kind that shown-transcript readers leave out. The tick and lock are remembered by
  session and card id, so an answered card stays answered across reloads and re-keyed rows.
- **A block list** (`kind="blocks"`) is a whole answer drawn: charts, a table, KPIs, a heatmap, a
  timeline, a flow, tick lists, a form, a calculator, a simulator and the small atoms around them.
  Every block type draws on both the Mac and the iPhone, from one renderer —
  blocks in `Sources/DuneCards/BlocksView.swift`, the same JSON the web page at `/app` draws.
- **A block this build does not know** is drawn as a readable line naming it, never dropped and never
  a crash; the rest of the answer still draws.
- **The interactive blocks** (actions, tiles, a form, a tick list) post your tap as the next message,
  through the same path a card's button uses. Where a surface cannot send — a quoted message, a
  preview — they draw as the questions and answers instead of as dead controls.

## Markdown in replies

Replies render as Markdown natively on the Mac and phone and in the browser at `/app`, and the edge
cases stay consistent across all three:

- **GitHub-style alerts** — `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and `[!CAUTION]`
  render as tinted callout cards with a symbol, title and body, on both app renderers and the browser.
- **Native renderers** recognise headings with up to three leading spaces and optional closing
  hashes, indented bullets, numbered steps and blockquotes, tab-separated markers, indented and
  tilde-fenced code blocks (including a fence containing backticks), escaped or unmatched backticks
  around table cells, and issue references such as `#123` as literal text.
- **The browser's host-side Markdown** (`duned/src/web/markdown.rs`) keeps long numeric identifiers
  literal in lists and tables, matches the same fence, list, divider and table boundary rules, and
  keeps closing smart quotes out of link destinations.

## Excel, Word and PDF files

Attach a document in either app and the bot reads it. The composer takes a `.xlsx`, `.docx` or `.pdf`
alongside pictures, the row in the transcript names the file and its size, and the text travels with your
message: a spreadsheet sheet by sheet with its rows, a Word document paragraph by paragraph with tables
flattened, a PDF page by page from its text layer.

- **What is sent** is the document's text, once, extracted on the host — every bot and both devices see
  the same thing. Bounds are stated rather than silent: 8 MiB per file, four files a message, 24 000
  characters a document, 50 PDF pages, 2 000 Word paragraphs and table rows, 12 sheets of 500 rows. A file
  cut at a bound says so in the host's log, and the block in the prompt names the sheet or page it came
  from.
- **Opening one** from the transcript needs no download step: the Mac opens Quick Look, the phone opens
  the share sheet with a preview. A file you sent is already cached on the device that sent it.
- **Scans are not read.** A PDF with no text layer is text-free to the host — no OCR runs, so photograph
  the page and send it as an image instead.
- **The way back.** A bot can write a file into its workspace and link it: the reply carries the same kind
  of row, downloaded from the host when you press it. Bots learn this from the bundled `office-files`
  skill, so a bot that has never read a file can still hand you one.

## Appearance and themes

Settings → **Appearance**. Several dark palettes, with **Midnight** the default, and **Parchment**
for daylight. Every window, sheet and tab tells the system which direction its palette faces, so
titles and grouped-row backgrounds follow the choice; a surface that shows a white title on a pale
background is missing that call.

## Arranging bot groups

Right-click a group's heading in the Mac's sidebar to **Move … Up** or **Move … Down**. The menu
items grey out at the ends of the list.

On the phone the same two verbs are on a category heading: long-press it, or tap the **⋯** at its
right edge — the visible door, since a long press on a heading is not something a person finds. The
phone has no **Pinned** or **Uncategorized** menu, because those two headings cannot move.

**Where the groups live.** On the host, in one file — `$DUNE_HOME/categories.json`, mode `0600`,
written atomically — and a bot's group is a field of the bot itself (`GET /v1/bots` carries
`category`). Creating a group, renaming one, rearranging the list (`PATCH /v1/categories` with the
whole order), deleting one (its bots fall back to **Uncategorized**; no bot is deleted) and filing a
bot (`PATCH /v1/bots/{bot}` with `{"category": …}`, `null` to clear) all go to that file, so the Mac
and the phone draw one grouping and a change on either is what the other reads next.

The arrangement is the host's, not the window's: it is stored beside the categories and both apps
read it, so a group moved on the Mac is in the same place on the phone. Until you move something the
list is alphabetical, which is how it has always been — so nothing has to be rearranged to look
like it did before this existed. A group created on the other device keeps its alphabetical place
until you arrange it, and **Pinned** and **Uncategorized** are the app's own headings: they sit
above and below the arrangement and never move.

The whole arrangement is written at once rather than "move this one up a slot", so two devices
arranging at the same time end up with the last arrangement written, never with two half-swaps.

## Renaming a group chat

The name lives on the room's row, not in the room's own chrome — a rename button beside the
transcript is the one place a name change does not look like it belongs.

- **iPhone/iPad:** long-press the room in the list → **Rename group chat…**
- **Mac:** right-click the room in the sidebar → **Rename group chat…**

The new name is sent to the host (`POST /v1/rooms/{id}/rename`), so it is
the room's name everywhere, not a label this device keeps.

## Unpairing and revocation

Removing a device in the app deletes its key — from the Keychain, and from the `0600` file an
unsigned Mac build keeps it in. On the host, revoking a device invalidates its outstanding tickets
immediately and leaves the other devices alone:

```bash
sudo cat /var/lib/duned/local.token                      # 0600, reminted at boot
curl -s -H "Authorization: Bearer $(sudo cat /var/lib/duned/local.token)" \
     http://127.0.0.1:8788/v1/devices
```

`duned` is loopback-only and every `/v1` route except `/v1/health` requires that local bearer. The
retired `/v1/pair/*` routes answer `410 Gone` with the sentence that names `duned user add`, and the
app never dials them.

## Bot computer

Both apps show the host's **shared** desktop — one screen, one browser profile, one set of logins for
every bot. There is no per-bot desktop to choose between.

- **iOS:** a bot's chat → ⋯ → **Bot computer**. The sheet shows a live thumbnail until you open it,
  then the live screen.
- **macOS:** the display button in the chat header (or ⋯ → **Bot computer…**) opens a right-hand
  panel beside the transcript; the panel's arrows put it full screen and bring it back.

The socket comes up **with the app**. Once *Let bots use this computer* is on, Dunebot connects at
launch and redials on its own after a drop — you do not have to open Settings to bring computer use
back, and opening Settings is not what switches it on.

**Start screen** brings the desktop up (it otherwise starts itself on a bot's first
`computer_use`, and stops after 30 idle minutes). **Open screen** attaches the viewer; the picture is
live but input is inert. **Take over** asks the host for the control lease and enables keyboard and
pointer; **Hand back** returns it. Closing the pane hands control back on its own, so a bot is never
locked out by a viewer you forgot.

**Full screen** is the arrows in the pane's header. On the Mac it takes the *window* full screen, so the
sidebar, the transcript and the traffic lights all go; leaving it the system's way (green button, ⌃⌘F)
puts the pane back in its panel. On the phone the pane drops its own header, the status bar and the
safe-area inset. Either platform keeps one floating bar over the picture: take over / hand back, zoom
−/+, the level, **Fit**, and the way out. `Esc` leaves it too, unless a text field has the caret.

While the picture is bigger than its frame it zooms and pans between 1× and 5×:

- **Mac:** pinch on the trackpad (or ⌘/⌃-scroll) zooms about the pointer, two-finger scroll pans while
  zoomed, and ⌥-drag pans. A plain drag is still the remote mouse — that is what take-over is for.
- **iPhone/iPad:** pinch zooms about the fingers, one-finger drag moves the remote pointer, and two
  fingers drag the picture while zoomed (a two-finger tap is still the right click).

Panning is clamped to the picture's own edges, and the click mapping stays exact at any zoom: noVNC
measures the canvas's *rendered* rect and the page divides its own transform back out
(`DUNEBOT-PATCHES.md` in each bundle), so a tap on a button in the zoomed picture presses that button.

While you hold control every bot is refused (`human_has_control`), because they share the same
screen — that is what makes "sign in once, then let the bot continue" work.

### The bot's computer on a Dunebot host

A Dunebot host is the machine; the bot's computer is a screen **on it**. `duned` starts that screen
itself, one per bot, when the pane is first opened or the bot asks for it:

- `Xvfb :90 … -screen 0 1440x900x24 -noreset` is the display. `-noreset` is what makes *resume* a
  resume: the desktop survives the last viewer leaving, so reopening the pane finds the windows where
  you left them instead of an empty root window.
- `x11vnc` serves it as RFB on loopback (`127.0.0.1:591x`), with no password, because the bind is the
  whole of the access control: the app reaches it through the host and a single-use ticket, never
  directly.
- **The desktop is a desktop, not a window manager.** `openbox` (with a right-click root menu),
  `tint2` (a panel with launchers, a window list and a clock), `pcmanfm` (icons on the desktop and a
  Dunebot sand-on-dusk wallpaper embedded in the daemon), `lxterminal`, and `xwallpaper`. `fluxbox` is
  gone: it drew a grey rectangle with a `Workspace 1` pill, which is exactly what the owner saw and
  reported. All of it is written per bot into `<state>/display/desktop/<bot>/`, and every asset is
  `include_bytes!`ed — nothing is fetched, so the frame is the same on a host with no network.
- **A Chromium is baked into the full image and started on the same screen**, one profile per bot,
  debugging port on loopback only. A bot drives it through `/v1/bots/{bot}/browser/*` (navigate,
  screenshot, click, type, keys, eval, and `fill`, which types a *vault item's* value without the bot
  ever seeing it), and opens or finds windows with `/v1/bots/{bot}/desktop/{launch,windows,focus}`.
- The **thumbnail** is one raw RFB frame turned into a PNG by the daemon, and **input** is one
  `PointerEvent`/`KeyEvent` on the same connection. Neither needs a screenshot binary or an X client in
  the image.

**What the host needs.** `Xvfb` and `x11vnc` for the screen; `openbox tint2 pcmanfm lxterminal
xwallpaper xprop xwininfo xdotool` for the desktop; `chromium` for the browser (`apk add …` on Alpine,
`apt-get install …` on Debian). The published image ships all of it. Without the screen the pane
does not fail silently: it shows
one sentence — *"this host has no display: Xvfb and x11vnc are not installed — install the screen
packages …"* — and `POST /v1/display/start` refuses with the same words. Without Chromium,
`GET /v1/bots/{bot}/browser` says so the same way (`installed: false`, one sentence naming
`apk add chromium`).

**The routes and the rules are in [`BOT-COMPUTER.md`](BOT-COMPUTER.md)** — every route with its shape,
the fill-from-the-vault rule and its masking rule, and what this browser does and does not do about
anti-bot services. Every bot also gets a bundled skill, `bot-computer`, that teaches it all of it.

**Turning it on and off.** Nothing to switch: the backend is chosen at boot (the host's own Xvfb +
x11vnc, or one container per bot) and printed in the boot line (`display: host (Xvfb + x11vnc run
here)`). `DUNE_DISPLAY_BACKEND=host|container` forces one; `DUNE_BOTDESKTOP_GEOMETRY` (default
`1440x900`) sets the screen's size; logs for one bot's screen are `<state>/display/<bot>.{xvfb,vnc,wm}.log`.
A screen that is already up after a `duned` restart is adopted from `<state>/display/<bot>.json` rather
than duplicated.

**Driving it without a pane.** `POST /v1/display/input` takes one event for a script or a bot —
`{"profile":"bob","kind":"pointer","x":40,"y":50,"button":1}` or `{"profile":"bob","kind":"key","text":"a"}`
— and answers `{"accepted": true, "screen": {"width": …, "height": …}}`. A click is move, press, release;
a point outside the screen is refused before anything is sent. The apps' own input still rides the
viewer socket, which is the right transport for a continuous stream of moves.

## Computer use on your own Mac

*Bot computer* above is the host's **shared** desktop, viewed from either app. The Mac has a second,
separate feature: **Settings → Computer → Let bots use this computer** makes *this Mac* the machine a
bot runs on, over one outbound socket — no SSH, no Remote Login, no inbound port.

- **A Mac registers with the host by minting a single-use socket ticket** (`POST /v1/token`, whose body
  may be empty when the Mac is signed in with an account) and dialling
  `/v1/local-computers/ws?ticket=…`. It re-dials with backoff, re-verifies on wake, and a revoke on the
  host stops the loop until the switch is turned back on.
- **A credential card** is a question the host mints and you answer once: a bot's secure entry, or a
  Vault entry. A `store` card's value goes straight into the host's vault and only the name is kept;
  a bot's secret is kept on the card and collected once. Neither ever comes back to the app, and a
  card that runs out says when it expired and tells the bot the value is unavailable.
- **Bot instructions** — the `mac-local-computer` skill — are written by the host on every start, on
  the row's Install button, and for a bot as it is created, into each bot's own harness home. The row
  says *Installed for N bots*.

The routes, the registration handshake, where a card's value lives and exactly what the install
writes: [`docs/LOCAL_COMPUTER.md`](LOCAL_COMPUTER.md).

## Notifications and badges

A bot's reply earns a notification when **that bot is not the one on screen** — a chat you are
reading has already told you. Both apps put the total waiting (bots and rooms together) on the
Dock tile or the app icon; zero clears it.

- Settings → **Notifications** (both apps; the iOS screen heads its section **Replies**) has one
  switch and a per-bot **quiet** list. A quieted bot still counts on its row and in the badge; it
  just never buzzes. The switch is shared by the two apps, the system permission is not.
- **Approval notifications can be answered from the banner.** An approval arriving while the app is
  not active carries **Approve Once** and **Deny** actions (also on Apple Watch); answering removes
  the notice and sends the decision.
- **The banner wears the face you chose.** A notification's icon is the bot's own avatar rather than
  the old shape picture, drawn at whatever size the system asks for.
- **macOS** delivers a banner as soon as the host reports the reply, even while the app is in the
  background, and clicking it opens that conversation.
- **iOS** delivers a banner while the app is running. Once the phone has put the app away there is
  no socket to hear with, so replies fall back to a background refresh that iOS schedules — expect
  delays in the tens of minutes, and only while the phone is awake.
- **A relay closes that gap, and it is the only way a sideloaded build can.** Push to an app needs a
  credential for the team that signed it, and a personal or AltStore install has none. So the host
  posts the banner to an app that already holds one: install **Bark** (free, App Store), copy the
  address it shows, and paste it into Settings → **Notifications** (both apps). **Send a test**
  proves it. From then on the host checks every bot's conversation on a
  ~10-second timer and pushes what is new, so a locked phone gets the banner promptly instead of
  whenever iOS decides to wake the app. Nothing is sent until an address is registered; the address
  is kept per device, and the same two rules still hold — a bot is never pushed about the chat on
  screen, and your own reply never rings.
- If a banner never appears, the first thing to check is the system permission: the app reports
  "Turned off in System Settings" (macOS) or offers a link straight to its iOS Settings page.

Drafts, pins and this switch are per-device; reactions are the host's now (see **Reactions** above), and
the unread counts themselves come from the host, so they survive a reinstall.

## Live Activity and the Dynamic Island

While a bot is working, an iPhone shows the turn on the lock screen and in the Dynamic Island: one
card naming the bot, what it is doing (thinking, the tool it is running, streaming the reply) and how
long it has been running. The running card ticks with the turn's own clock, names the running tool
call in the same words as the in-chat status line, lists up to two calls behind it with a step count,
and ending text says how long it took ("45 s", "2 min"). When the turn ends the card stays and says
"Done · N steps" with the first ~120 characters of the reply. A pending approval switches the card to
"Waiting for you" as soon as the request is stored; the compact island pill stays the status word only.

- **It stays until you remove it.** The card is never dismissed by the app: it keeps its place in the
  Dynamic Island and on the lock screen until it is swiped away (or the system's own eight-hour limit is
  reached), so an answer you asked for is still there when you pick the phone up.
- **One card per turn.** A second turn updates the card that is already up instead of stacking another.
- **Leftovers are swept.** A card outlives the process that made it, so one left by a quit mid-turn is
  turned into "Done" the next time the app launches rather than left claiming to work.
- **Glass, not a panel.** The card carries no fill of ours: the lock screen's own material shows through,
  with the bot's accent on the mark and the status line.
- **iOS only.** The Mac has notifications and the badge instead. A phone with Live Activities switched
  off keeps working normally — the app records why no card appeared once in its client log (feature
  off, no ActivityKit, no turn running) rather than on every turn.

The extension is its own bundle, `<app bundle identifier>.liveActivity`. It draws in the app's two palette colours as
literals, because an extension is its own process and linking the design system into it to read two
integers would only make it slow to launch.


### iOS settings: edit secrets and remove other devices

In **Settings → Secrets vault**, tap the pencil beside an existing secret (or swipe and choose
**Edit**). The editor supports renaming and replacing the value. The replacement field starts
empty; leaving it blank preserves the stored value. Saved secret values are never fetched for display.

In **Settings → Paired devices**, **Revoke and remove all other devices** asks for confirmation,
keeps the current phone signed in, revokes each other active device/session, then removes its record.
Already revoked records are removed too. The list is refreshed before and after cleanup; the action
is unavailable unless the current identity can be verified. A host/account change stops the batch.
Failed removals remain visible with an error and can be retried. Other devices must sign in again;
uploads stored specifically for removed sessions may also be deleted. Existing individual Revoke
and Remove controls remain available.
