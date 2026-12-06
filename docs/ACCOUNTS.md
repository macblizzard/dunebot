# Accounts: username, password, and the session behind it

The host has **one way in**: an **account** — a username, a password, and a session that outlives the
page. Pairing codes, QR codes and invite links were removed. The first account is created on the host
itself: by the **`/setup` wizard** in a browser on first boot (§0), or by `duned user add` when there
is no browser near it. Every app and the web app then sign in with a username and password.

A session row is the same credential everywhere. The only legacy path kept is a device that was
paired *before* the removal: its saved `{device_id, refresh_token}` still mints an access token from
`POST /v1/token`, so upgrading does not sign it out. Nothing mints a new pair.

```
POST /v1/account/login      username + password  ─┐
GET  /app/login             the same login route ─┼─► sessions (one row per sign-in)
                                                  │        │
                                                  │        ├─► require_device (the one gate)
                                                  │        └─► GET /v1/account/sessions (the list)
POST /v1/token              a session bearer      ─┘   (a legacy device pair still exchanges too)
```

---

## 0. First boot: the setup wizard

A host with **no user** is not signed-in-able and not useful. It presents one page instead: `/setup`,
served by `duned` itself. Every `/app` page — the sign-in page included — answers `303` to it while
the account table is empty, and the moment an account exists the wizard answers `404` and is never
served again. There is no re-run, no flag that reopens it and no way to make a second first owner.

### The two paths

| How | For | What happens |
|---|---|---|
| **The wizard** — open `http://<host>:8788/setup` (or the host's LAN address) in a browser | the machine most people have: `docker compose up -d`, then a browser | creates the account, records how the host is reached, signs the browser in and lands on the bot list |
| **The CLI** — `printf '%s\n' "$PW" \| duned user add mo` | a headless host, a script, a state directory with no browser near it | creates the account only; the wizard is gone the next time the app is opened, and Settings records the mode later |

`duned status` says which one is pending, in one line:

```
warn  setup            setup is pending — no account yet: open /setup in a browser, or `duned user add <name>`
```

### What the wizard asks, and what it writes

One screen, one POST, no script (`script-src 'self'`, and the page carries none of its own):

1. **The account.** Username, password, password again. The same validation and the same argon2id
   hashing as `duned user add` (`accounts::valid_username`, `accounts::valid_password`,
   `accounts::hash_password` — 64 MiB, t=3, p=1): one `users` row, `pw_hash` a PHC string, and the
   password itself is never stored, never echoed back into the page and never logged. The page says
   plainly that this password is the only way in and that there is no recovery except
   `duned user reset` on the host.
2. **How this host is reached.** *This computer or my LAN* — plain HTTP on the published port, where
   **the password is the whole perimeter**. Or *Tailscale* — tailnet-only HTTPS behind the
   `tailscale serve` sidecar. The daemon cannot join a tailnet itself, so the page reads the
   environment (`DUNED_TRUST_PROXY` for the sidecar, `TS_AUTHKEY`/`TS_AUTH_KEY` for a configured key,
   and a DNS name from `DUNED_TAILNET_NAME`/`TS_DNS_NAME`/`TS_HOSTNAME`/`DUNED_PUBLIC_HOST`) and says
   one of three true things: the sidecar is running (and here is the address), an auth key is
   configured but the sidecar is not running (start the profile and reload), or no tailnet is
   configured (put a key in `TS_AUTHKEY` and start the profile). It never claims to have joined one.
3. **The host's name.** Optional; defaults to the container's hostname. Shown in the rail and on
   Settings instead of a placeholder.

What it writes, besides the `users` row:

| Where | Field | Meaning |
|---|---|---|
| `documents` row `setup` | `exposure` | what the owner chose: `lan` or `tailscale` |
| | `observed_at_setup` | what the process could see when setup completed — `lan` when the sidecar was not up yet, so the record can be checked rather than believed |
| | `host_name` | the display name |
| | `tailnet_name` | the address the wizard saw, when there was one |
| | `completed_at` | when |

A `documents` row because it is written once and read by one key; it survives an engine swap like
every other bridge-owned fact, and a missing or half-written one is treated as "no record" rather than
guessed at.

### Changing it afterwards

**Settings → Connection** shows the recorded choice, the mode the host is actually running, and a
**Change** control that explains what to do. It cannot switch anything: it records what the process can
see. Asking it to record `tailscale` while no sidecar is running is refused (`409`) with the reason —
so "Tailscale" can never be written down on a host that is still on a plain port, and no switch happens
silently. To actually move, change the deployment (start the tailnet compose profile, or unpublish the
port), then record the mode it is running.

### Redoing it

**There is no supported way to run first boot twice.** The wizard keys on "no users", so it is gone for
good once an account exists. What exists instead:

* a forgotten password: `duned user reset <name>` on the host (revokes that user's sessions);
* a wrong connection mode: Settings → Connection, above;
* a wrong host name: Settings, any time;
* a fresh start: point `DUNED_HOME` at an empty directory (a new volume, a new `/data`). That is a new
  host — the old accounts, sessions, bots and transcripts do not come with it.

---

## 1. What is stored, and in what form

| Table | Row | Form |
|---|---|---|
| `users` | one per person | `id`, `username` (unique, `COLLATE NOCASE`), `pw_hash`, `pw_params`, `created_at`, `disabled_at` |
| `sessions` | one per sign-in | `id`, `user_id` (NULL only on a row a pairing code wrote before pairing was removed), `token_hash`, `created_at`, `last_used_at`, `expires_at`, `revoked_at`, `label` |

* **Passwords are argon2id**, 64 MiB of memory, three iterations, one lane, via RustCrypto's `argon2`
  (0.5) — pure Rust, no C, no interpreter, four crates added to the lockfile (`argon2`,
  `password-hash`, `blake2`, `base64ct`) and none of them needs anything the image does not already
  have. `pw_hash` is a complete PHC string, salt included: `$argon2id$v=19$m=65536,t=3,p=1$<salt>$<tag>`.
  `pw_params` repeats the parameters in a readable form so a later change can tell which rows predate
  it without parsing every hash.
* **Session tokens are 256 bits** from the OS RNG, base64url, handed to the caller once. The database
  holds `sha256(token)` and nothing else. A dump of `bridge.db` therefore yields no usable bearer.
  The unsalted hash is deliberate and safe here: the input is a 256-bit random value, not a human
  password, so there is no dictionary to walk and the lookup has to be by hash.
* `bridge.db` is `0600` (with `-wal`/`-shm`), exactly as before; nothing here loosened that.

Expiry is checked on **every** authenticated request, inside `route::require_device` — the same
function that checks a session or a legacy device ticket. There is one gate:

* **absolute: 30 days** from `created_at`. Signing in again is the only way past it.
* **idle: 7 days** from `last_used_at`, which every authenticated request moves forward.
* A session that hits either limit is *revoked on the spot* (`revoked_at` set), not silently ignored,
  so the device list says what happened.

---

## 2. The routes

Same `/v1` prefix and the same `{"detail": "…"}` error shape as every other route.

| Route | Body / auth | Answers |
|---|---|---|
| `POST /v1/account/login` | `{username, password, label?}` | `{token, session_id, expires_at, idle_expires_at, absolute_ttl, idle_ttl, user, protocol_version}` |
| `POST /v1/account/logout` | bearer session | `{revoked, session_id}` |
| `GET /v1/account/session` | bearer session | `{session_id, user, label, paired, created_at, last_used_at, expires_at, idle_expires_at}` |
| `GET /v1/account/sessions` | bearer session | `{sessions: [{session_id, user, label, paired, created_at, last_used_at, expires_at, revoked_at, live, current}]}` |
| `DELETE /v1/account/sessions/{id}` | bearer session | `{revoked, session_id, paired, sockets_closed, revoked_at}` |
| `DELETE /v1/account/sessions/{id}/revoked` | bearer session | `{removed, id}`, or 409 for a live session, 404 for an unknown id |

* **`login` is create-or-login.** With no user in the database at all, a permitted caller becomes the
  first account (see §3 for who is permitted). With a user present it is a plain sign-in and can never
  create a second account.
* **`logout`** revokes the session that called it. It answers 200 even when the bearer has already
  expired: "sign out" must not fail at the one moment it is being used.
* **`sessions`** is the device list — every sign-in, live *and* revoked, with `paired: true` only on a
  legacy device row written before pairing was removed. `current: true` is the row you are using.
* **`delete`** revokes a sign-in. When the session id is a legacy device id (how `pair/claim` used to
  write it), it also revokes the `devices` row, nulls its refresh hash and closes its open relay
  sockets — one action, both tables. `DELETE /v1/devices/{id}` does the mirror image.
* **`…/revoked`** is the second step, and only for a row that is already revoked: it forgets the
  session — the row, plus the `devices` row, uploads and banner target when a legacy pairing stands
  behind it — and answers `{removed, id}`. A live session is refused with the sentence that names the
  revoke, and an unknown id is a 404 that names it. The apps' **Remove** calls this for a signed-in
  phone and `DELETE /v1/devices/{id}/revoked` for a paired one.

The sign-in **page** at `/app/login` posts the same credentials to the same handler
(`accounts::create_or_login`) and sets the same `dune_web` cookie the app already issues — HttpOnly,
SameSite=Strict (and `Secure` when the host is behind the trusted HTTPS proxy), no inline script, the
same self-hosted CSS as the rest of the page. A browser that
signs in this way holds a real session row, so it appears in the device list and a revoke from a phone
logs it out on its next request. There is no pairing card and no code field: an old `/app?code=…` link
lands here with the sentence that pairing was removed.

---

## 3. Throttling and first run

| Counter | Limit | Window | Counts |
|---|---|---|---|
| per username | 5 | 15 min | failures only |
| per IP | 10 | 1 min | every attempt, right or wrong |

* A success **clears** the username counter; a person who mistypes twice and then gets it right does
  not carry those two into the next window.
* The username key is the lowercased name, because `Mo` and `mo` are one account (`COLLATE NOCASE`).
* Both are **windows, never bans.** A throttled caller gets `429` and `retry_after`. **What a
  locked-out owner does next:** wait out the window (fifteen minutes at worst) and try again, or run
  `duned user reset <name>` from the host. Pairing is gone, so the host shell is the recovery path. No
  administrator is needed and no permanent lock exists to unlock.
* **Constant work.** Every credential failure — unknown user, disabled user, wrong password — runs
  exactly one argon2 verify. When there is no user row, the password is verified against a dummy
  argon2id hash generated at the same parameters. So the answer takes the same ~100 ms either way and
  cannot be used to enumerate usernames.
* **Indistinguishable failure.** One sentence, one status: `401 {"detail": "incorrect username or
  password"}`. Wrong user and wrong password take the same path to the same bytes.

**First run.** The daemon creates nothing. On a fresh state directory it logs one line, serves the
wizard at `/setup` (§0), and redirects every `/app` page there:

```
accounts: no user yet — open /setup in a browser on this host (it creates the owner and records how
the host is reached), or run `duned user add <name>` for a headless host
```

```
duned user add mo          # prompts, echo off, twice
printf '%s\n' "$PW" | duned user add mo   # the same, scripted (a container's first boot)
duned user list [--json]
duned user reset mo        # new password — and every session of that user is revoked
```

The password is **never an argument**: an argument is in `ps` for every process on the box and in the
shell's history file. `duned user reset` is the whole leak-response procedure: new password plus every
session of that user revoked, in one command.

**Who may bootstrap over HTTP.** The web app no longer offers this: the sign-in page redirects to
`/setup` while no account exists, and the wizard is the only page that creates the first owner.
`POST /v1/account/login` — the route an app or a script calls — still creates the first account, and
only when the request comes from a loopback peer that did not arrive through a proxy
(`tailscale serve` sets `X-Forwarded-For` / `Tailscale-User-Login`, which is how a request that arrives
over the tailnet is recognised) — or when `DUNED_ACCOUNT_BOOTSTRAP=1` is set explicitly on the service.
A public or tailnet caller can therefore never claim an empty host by being the first to connect. With
that set, the first caller *does* win, which is why it is off by default. The documented way is still
`duned user add`, which closes the window before the port is exposed.

---

## 4. What an operator must do

**On a LAN-only host, the password is the perimeter.** There is no tailnet identity in front of the
port and no second factor behind it: anyone who can reach the listener and knows a username and
password is in, with the host's full authority. Put the host on a network you trust, or put TLS and
an authenticating proxy in front of it. Nothing else in this section replaces that.

1. **Terminate TLS in front of this port.** `duned` speaks plaintext on a loopback address and has no
   TLS of its own; the documented deployment is `tailscale serve`, which terminates TLS 1.3 and adds
   the device identity. If the port is published beyond loopback, a reverse proxy with a real
   certificate is **yours to run** — a password sent over plain HTTP is a password given away.
2. **Create the first user before exposing the port**, with the `/setup` wizard (§0) or
   `duned user add <name>`. That closes the bootstrap window entirely, whatever
   `DUNED_ACCOUNT_BOOTSTRAP` says.
3. **Reset rather than delete.** There is no `user delete` on purpose: `duned user reset <name>`
   replaces the password and revokes every session of that user, which is what "this account may have
   leaked" needs. Deleting the row would leave the sessions behind (they are keyed on the user id).
   To disable an account outright, set `users.disabled_at` — a disabled user cannot sign in, and the
   refusal is the same `401` as a wrong password.
4. **Review the device list** (`GET /v1/account/sessions`) after anything that makes you uneasy. Each
   row names its label, when it was last used, and when it dies.

---

## 5. What this does *not* protect against — read this list

Being honest about the gaps is more useful than a longer feature list.

* **No MFA, no second factor, no WebAuthn.** A password is the entire secret. Anyone who learns it can
  sign in from anywhere the port is reachable. **On a LAN-only host that is the whole security model**:
  there is no device identity or TLS layer to fail closed, so the network boundary and the password are
  all that stand between a caller and the host.
* **No mailer, therefore no password reset over email, no notification of a new sign-in, and no
  lock-out-by-email.** Recovery is a command on the host (`duned user reset`). If you lose both the
  host and the password, you are out until you reach the host.
* **A password sent over plaintext HTTP is lost.** Nothing here can tell whether the connection was
  TLS. §4.1 is not a suggestion.
* **No protection against a compromised host.** An attacker who can read `bridge.db` sees every
  username and password hash and can insert a session row directly. If they can read the process
  memory at sign-in they have the password. There is no HSM, no sealed key, no separate auth service.
* **Argon2 parameters are fixed in the binary**, not per-user. Strengthening them later means raising
  the constants; existing hashes keep verifying (the PHC string carries its own parameters) but are
  only as strong as when they were written.
* **The throttles are per process and in memory.** A restart empties them, and two daemons behind one
  load balancer would count separately. They are a rate, not a lock: the goal is that guessing costs
  time, not that an attacker is ever refused forever.
* **No account enumeration protection beyond the login response.** The sign-in page and the JSON route
  answer identically for unknown users, but `duned user list` needs a shell on the host and therefore
  is not a leak; nothing else in the surface takes a username.
* **No per-account authorisation model.** There is one host, and a session on it is a session on it:
  see §6. Multiple users share one instance's full authority. Accounts separate *people's sign-ins*,
  not *their powers*.
* **No brute-force protection against an attacker who already holds a valid session token** — a stolen
  token is a session until it expires or is revoked. Revoke it (§2).
* **Usernames are ASCII-only** (`COLLATE NOCASE` is an ASCII comparison). A non-ASCII name is refused
  at creation rather than silently matching something else.
* **No audit of failed attempts beyond the process log line.** There is no durable record of "who tried
  what"; `audit.jsonl` carries HTTP outcomes, not usernames and never passwords.
* **The session cookie is not bound to a device key.** The native apps keep an Ed25519 key in the
  Keychain; the browser path has no such binding, so a copied cookie works from another browser.

---

## 6. What a compromised session can and cannot do

A session token is a **host credential**, the same class of credential a device paired before the
removal holds.

**Can:**

* call every `/v1` route that accepts a bearer — the bot roster, conversations, sending prompts,
  approvals, uploads, downloads, cards, provider and model settings, the update route;
* open the WebSocket relay and read the conversation the host relays;
* list and revoke **other** sessions on this host (that is what the device list is for), so a stolen
  token can sign the owner out of their own devices — a nuisance, and a detectable one;
* read the web app at `/app/*` if it is pasted into a cookie.

**Cannot:**

* read any password, hash, or another session's token: none of them is ever returned by a route;
* mint a pairing code — pairing was removed, and `/v1/pair/*` answers `410 Gone` for every caller;
* authenticate as the host's local CLI principal (`local.token` is a separate 0600 file, never
  derivable from a session);
* change a password. There is deliberately no "change password" route: only `duned user reset` on the
  host can, so a stolen session cannot lock the owner out of the account;
* survive its expiry. Thirty days absolute, seven days idle, and a revoke takes effect on the next
  request because the gate reads the row every time;
* act after `duned user reset` — that command revokes every session of the user.

The blast radius is "everything the host can do, until you notice". That is why the device list exists
and why `reset` revokes. There is no second door to fall back on: recovery is `duned user reset` on the
host, and a host you cannot reach is a host you cannot get back into.
