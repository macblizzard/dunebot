# Accounts: username, password, and the session behind it

The host has two ways in. A **pairing code** is for a device that can show a QR: `duned pair` mints a
thirty-second code, the app redeems it, and that device is paired. An **account** is for a person on a
phone or a browser bookmark with no code to hand: a username, a password, and a session that outlives
the page.

They are not alternatives. Both mint the same `sessions` row, so a device that arrived by code appears
in the same device list, is revoked by the same route, and dies at the same expiry. Nothing in the
pairing path was removed to make room for this.

```
POST /v1/account/login      username + password  ─┐
POST /v1/pair/claim         a redeemed code      ─┼─► sessions (one row per device)
GET  /app/login             the same login route ─┘        │
                                                           ├─► require_device (the one gate)
                                                           └─► GET /v1/account/sessions (the list)
```

---

## 1. What is stored, and in what form

| Table | Row | Form |
|---|---|---|
| `users` | one per person | `id`, `username` (unique, `COLLATE NOCASE`), `pw_hash`, `pw_params`, `created_at`, `disabled_at` |
| `sessions` | one per device | `id`, `user_id` (NULL when a pairing code minted it), `token_hash`, `created_at`, `last_used_at`, `expires_at`, `revoked_at`, `label` |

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
function that checks a pairing ticket. There is one gate:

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

* **`login` is create-or-login.** With no user in the database at all, a permitted caller becomes the
  first account (see §3 for who is permitted). With a user present it is a plain sign-in and can never
  create a second account.
* **`logout`** revokes the session that called it. It answers 200 even when the bearer has already
  expired: "sign out" must not fail at the one moment it is being used.
* **`sessions`** is the device list — password sign-ins *and* paired devices, live *and* revoked, with
  `paired: true` on a session that a `devices` row stands behind. `current: true` is the row you are
  using.
* **`delete`** revokes a device. When the session id is a device id (which is how `pair/claim` writes
  it), it also revokes the `devices` row, nulls its refresh hash and closes its open relay sockets —
  one action, both tables. `DELETE /v1/devices/{id}` does the mirror image.

The sign-in **page** at `/app/login` posts the same credentials to the same handler
(`accounts::create_or_login`) and sets the same `dune_web` cookie the app already issues — HttpOnly,
SameSite=Strict, no inline script, the same self-hosted CSS as the rest of the page. A browser that
signs in this way holds a real session row, so it appears in the device list and a revoke from a phone
logs it out on its next request. Pairing by code on that page still works, unchanged.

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
  locked-out owner does next:** wait out the window (fifteen minutes at worst) and try again, or use a
  pairing code, or run `duned user reset <name>` from the host. No administrator is needed and no
  permanent lock exists to unlock.
* **Constant work.** Every credential failure — unknown user, disabled user, wrong password — runs
  exactly one argon2 verify. When there is no user row, the password is verified against a dummy
  argon2id hash generated at the same parameters. So the answer takes the same ~100 ms either way and
  cannot be used to enumerate usernames.
* **Indistinguishable failure.** One sentence, one status: `401 {"detail": "incorrect username or
  password"}`. Wrong user and wrong password take the same path to the same bytes.

**First run.** The daemon creates nothing. On a fresh state directory it logs one line and serves:

```
accounts: no user yet — create one with `duned user add <name>` (reads the password from stdin or a
prompt), or sign in on this host and the first sign-in creates it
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

**Who may bootstrap over HTTP.** `POST /v1/account/login` (and the sign-in page) creates the first
account only when the request comes from a loopback peer that did not arrive through a proxy
(`tailscale serve` sets `X-Forwarded-For` / `Tailscale-User-Login`, which is how a request that arrives
over the tailnet is recognised) — or when `DUNED_ACCOUNT_BOOTSTRAP=1` is set explicitly on the service.
A public or tailnet caller can therefore never claim an empty host by being the first to connect. With
that set, the first caller *does* win, which is why it is off by default.

---

## 4. What an operator must do

1. **Terminate TLS in front of this port.** `duned` speaks plaintext on a loopback address and has no
   TLS of its own; the documented deployment is `tailscale serve`, which terminates TLS 1.3 and adds
   the device identity. If the port is published beyond loopback, a reverse proxy with a real
   certificate is **yours to run** — a password sent over plain HTTP is a password given away.
2. **Create the first user before exposing the port**, with `duned user add <name>`. That closes the
   bootstrap window entirely, whatever `DUNED_ACCOUNT_BOOTSTRAP` says.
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
  sign in from anywhere the port is reachable.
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

A session token is a **host credential**, the same class of credential a paired device holds.

**Can:**

* call every `/v1` route that accepts a bearer — the bot roster, conversations, sending prompts,
  approvals, uploads, downloads, cards, provider and model settings, the update route;
* open the WebSocket relay and read the conversation the host relays;
* list and revoke **other** sessions on this host (that is what the device list is for), so a stolen
  token can sign the owner out of their own devices — a nuisance, and a detectable one;
* read the web app at `/app/*` if it is pasted into a cookie.

**Cannot:**

* read any password, hash, or another session's token: none of them is ever returned by a route;
* mint a pairing code (`POST /v1/pair/start` is loopback-only and refuses a proxied caller — a session
  does not change that);
* authenticate as the host's local CLI principal (`local.token` is a separate 0600 file, never
  derivable from a session);
* change a password. There is deliberately no "change password" route: only `duned user reset` on the
  host can, so a stolen session cannot lock the owner out of the account;
* survive its expiry. Thirty days absolute, seven days idle, and a revoke takes effect on the next
  request because the gate reads the row every time;
* act after `duned user reset` — that command revokes every session of the user.

The blast radius is "everything the host can do, until you notice". That is why the device list exists,
why `reset` revokes, and why the pairing path was kept: a code can be minted on the host and used to
get back in without touching the account.
