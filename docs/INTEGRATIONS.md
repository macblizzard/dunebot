# Integrations

Dunebot's Integrations screen connects your own Google account to the agent, so a bot can read your mail,
check a calendar or look something up on a map without you copying anything into the chat.

Nine services: the six Google ones — Gmail, Calendar, Drive, Docs, Sheets, Maps — plus GitHub, Cloudflare
and Vercel. GitHub joins the OAuth group, so its Connect is the same press as Google's; Cloudflare and
Vercel connect with an API key. The connection is yours: it runs through
[Composio](https://composio.dev) with **your** project key, and the tokens stay on Composio's side. Your
host holds only the key. No account, no relay, no service of ours in the path.

## How it works

1. You paste your Composio project key into **Settings → Integrations** — the *Composio key* card, on the
   Mac, the phone or the web app. It is written `0600` at `<state>/integrations/composio.key` (under `/data`
   in the container), in a `0700` folder, and never in a unit file: a key in a systemd unit is visible to
   anyone who can run `systemctl show`. See [The two integration keys](#the-two-integration-keys).
2. You press **Connect** on a service. Dunebot asks Composio for a fresh connection, and you finish the consent
   on Google's own page.
3. The bot gets a *tool*, not a password. It calls the service; it never sees a token.

Nothing is shared between two people: one host, one Composio project, your accounts.

## Connecting a service

Open **Settings → Integrations** in the Mac app or the Integrations tab on the phone. Each service is a card;
press **Connect** on the one you want. The browser opens on Google's consent page, you approve it, and the card
turns to **Connected**.

If the card says it is not configured, the project key is missing or wrong — add it on the host and reload.
A service can be connected but show nothing until it is `ACTIVE` on Composio's side; Dunebot reports
`INITIALIZING` as not connected rather than pretending.

## More than one account

Connect the same service again and you get a second account. Give each a name you will recognise — Dunebot
fills in the address it finds on the account, and you can rename it later:

```
mnoman1942
dna.mailbox
```

That name is what the bot uses when it acts, so make it the one you would say out loud. Two Gmails with no
names are two identical cards, and "send it from Gmail" then has no safe meaning.

Disconnecting is per account, by id — never "disconnect gmail", which would have to guess which one you meant.

## The services

The list comes from the host's own catalogue, so this table cannot drift from the code without a check
failing (`Tools/site/check_drift.py`, `catalog`). Adding a service to `CATALOG` in
`duned/src/integrations.rs` adds it to the app and requires a line here.

| Service | Slug | What it is for |
|---|---|---|
| Gmail | `gmail` | Read, search and send mail |
| Google Calendar | `googlecalendar` | See and change your calendar |
| Google Drive | `googledrive` | Find and open files |
| Google Docs | `googledocs` | Read and write documents |
| Google Sheets | `googlesheets` | Read and edit spreadsheets |
| Google Maps | `googlemaps` | Places, directions and distance |
| GitHub | `github` | Repos, issues and pull requests |
| Cloudflare | `cloudflare` | DNS, cache and Workers |
| Vercel | `vercel` | Deployments, domains and projects |

The screen offers only these nine: a card for anything else would promise a connection no host can
make. A toolkit Composio does not support on your plan is reported as unavailable instead of pretending
to connect.

Most of these are toolkits where **Composio manages the OAuth app**, so Connect opens a consent page and there
is nothing to set up.

### Services you connect with a key

Cloudflare and Vercel have no Composio-managed OAuth app, so their card asks for a key instead of opening a
browser. **Connect with a key** opens a small form with exactly the fields Composio lists for that service —
never a hard-coded guess:

| Service | What it asks for |
|---|---|
| Cloudflare | Global API Key (stored as a secret) **and** the account email |
| Vercel | Access Token (secret), with an optional team id |

The value goes from the app to the host and straight on to Composio. It is not stored on the host, not
returned in any response and not written to the audit log — only the resulting account id and status come back.

**Netlify** is not offered: Composio provides it only as an MCP toolkit, which the host does not speak.

## What a bot can do with it

Once a service is connected, the agent uses it the way it uses any other tool: read the newest message from a
sender, list tomorrow's appointments, look up the code a site just emailed you. The `integrations` skill
documents the calls; the bot does not need new credentials and you do not need to paste anything into the chat.

It also supplies one-time codes: with Gmail connected, a bot reads the code a site just emailed you and
hands it straight to the sign-in flow, so you are asked only for your password.

## Where your data lives

- **Tokens** — on the Composio side, under your project key. Dunebot stores the key, not the tokens.
- **The key** — `<state>/integrations/composio.key`, `0600`, on the host that runs `duned`.
- **Account names** — in `duned`'s state, alongside the connection ids. They are labels, not
  credentials.
- **Mail, calendars, files** — never copied into Dunebot. The bot reads them when it acts, through Composio.

## The two integration keys

Two host-level keys are typed into the Integrations panel rather than kept in a shell:

| Card | Stored at | What it is for |
|---|---|---|
| Composio key | `<state>/integrations/composio.key` | The project key that powers every service card above |
| Tailscale API key | `<state>/integrations/tailscale.key` | Reading and managing your tailnet's devices — for the network features that come later. Nothing uses it yet. |

Both are written the same way: `0600` from the moment the file exists, in a `0700` folder, one line, and
never read back. The card shows `••••` plus the last four characters (only for a key of 12 or more), the
**source** that is in force, and the path. Nothing else about the value ever leaves the host — not in an
answer, not in a log line, and not in the audit, which records the integration's *name* and the outcome.

### Which source wins

The routes resolve a key in this order, and the card's "source" line names the one that won:

1. `stored` — the file above, written by **Save** in an app.
2. `environment` — `DUNE_COMPOSIO_API_KEY` (Composio) or `TAILSCALE_API_KEY` (Tailscale) in the host's
   process environment, and for Composio also the older `COMPOSIO_API_KEY`.
3. `env-file` — the same names in the host's `.env` (`DUNE_HOME/.env`).
4. `legacy-file` — Composio only: `/etc/dune/composio.key`, the path the screen used to point at.
5. `none` — no layer has a key.

A host configured the old way therefore keeps working with no migration: the card reads
`From the host's environment` (or `From the old key file`) and the services stay live. Saving a key from an
app adds the `stored` layer, which wins; **Remove** deletes only that file, so the environment key is back in
force — which is why the card can still say a key is configured after a remove.

### Rotating a key

1. Create the new key in the service's own dashboard (Composio → project settings; Tailscale → **Settings →
   Keys**).
2. **Settings → Integrations**, press **Remove** on the card, then paste the new key into the field and
   **Save**. The card answers with the new mask and source.
3. Press **Refresh** so the service cards re-read Composio with the new project key.

If the key lives in the environment instead, change it there and restart `duned`; the card's source flips to
`environment` on the next read. Removing the stored file is enough to fall back to it — no restart needed to
switch *from* a stored key.

### The routes

```text
GET    /v1/integrations/composio            → {name,label,purpose,configured,mask,source,path}
POST   /v1/integrations/composio    {key}   → the same shape after the write
DELETE /v1/integrations/composio            → {…, removed}
GET|POST|DELETE /v1/integrations/tailscale  — identical
```

All six are behind the device gate (an `Authorization` header carrying the device's bearer token), like
every other `/v1` route, and the web app reaches them through its own session + CSRF form on the providers
page.

## Troubleshooting

- **"could not reach the host"** on the phone — the pairing is stale; re-pair from the Mac app.
- **A card says Connected but the bot gets nothing** — the account is `INITIALIZING`, or the key lacks that
  toolkit on your Composio plan. Check the Composio dashboard.
- **The key card says "From the host's environment" and Remove does nothing** — the stored file is gone and
  the environment is supplying the key. Change it in the environment (and restart `duned`) to rotate it.
- **Two accounts, wrong one used** — rename them. The bot acts on the name you gave, so an unnamed pair is
  ambiguous by construction.

## Keeping this current

The app's catalogue and this table come from **one** list, `CATALOG` in
`duned/src/integrations.rs`. `Tools/site/check_drift.py catalog` fails when a catalogue entry is missing
from this page, or when this page names a service the code no longer has.
