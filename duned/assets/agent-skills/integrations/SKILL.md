---
name: integrations
description: Use the owner's connected mail, calendar and files.
managed_by: dune-bridge
---

# The owner's connected accounts

The owner connects their own accounts to this host through Composio. When they are connected you
can read and act in them — mail, calendar, files, documents, sheets, places, repositories,
deployments — on their behalf.

The script below is the whole contract. It speaks to the host; the host speaks to Composio and holds
the project key, so you never see a token.

## What is connected, and which account

```bash
@@BIN@@/dune_integrations.py list
```

```
gmail	acc_work_1111	work
gmail	acc_home_2222	personal
github	acc_gh_3333	work
```

Each line is **service, account id, label**. The id is what `run --account` takes, and the label is
the owner's word for it; either works. Nothing listed means nothing is connected: say so and stop.
Do not try to work around a missing account, and never ask for a password or a token.

If the command exits non-zero saying it **could not ask Composio**, this host learned nothing — that
is a key or network fault on the host, not an empty account list. Say which one, and do not tell the
owner nothing is connected.

## The exact tool names, and what they need

```bash
@@BIN@@/dune_integrations.py tools github
```

```
GITHUB_LIST_REPOSITORIES_FOR_THE_AUTHENTICATED_USER	List repositories for the authenticated user
GITHUB_CREATE_ISSUE	Create an issue	required: owner, repo
GITHUB_LIST_COMMITS	List commits	required: owner, repo
...
```

Use these names exactly. Guessing (`send_email`, `list_messages`) wastes a turn and gets a
tool-not-found back.

The `required:` suffix comes from the tool's own JSON schema, which the host copies from Composio's
listing. So does the rest of `input_parameters` when you read the route directly:

```
GET /v1/integrations/github/tools?limit=200
```

```json
{
  "tools": [{
    "slug": "GITHUB_CREATE_ISSUE",
    "name": "Create an issue",
    "description": "Create an issue in a repository",
    "input_parameters": {
      "type": "object",
      "properties": {"owner": {"type": "string"}, "repo": {"type": "string"}},
      "required": ["owner", "repo"]
    }
  }],
  "limit": 200, "offset": 0, "returned": 100, "total": 130,
  "has_more": true, "complete": false, "next_cursor": "100"
}
```

Read `input_parameters` before a write instead of guessing `owner`, `repo` or `per_page`. Nothing in
that object is invented by this host; it is Composio's schema passed through.

### Paging: fifty is a window, not the catalogue

The script follows `next_cursor` until the listing says it is complete, so `tools` shows every tool.
If you call the route yourself, do the same:

```bash
GET /v1/integrations/github/tools?limit=200
GET /v1/integrations/github/tools?cursor=100
```

- `limit` is 1–200 (default 50). Anything above 200 is refused with 422 rather than silently cut.
- `cursor` is opaque: pass `next_cursor` back verbatim. `offset=<n>` does the same job.
- `total` is present when Composio gives one; `has_more` and `complete` always are.
- `complete: false` means there are more rows — never treat the page you have as the whole toolkit.
  This is exactly how `GITHUB_LIST_REPOSITORIES_FOR_THE_AUTHENTICATED_USER` stayed invisible.

## Reading and acting

```bash
@@BIN@@/dune_integrations.py run --tool GMAIL_FETCH_EMAILS \
  --account acc_work_1111 --args '{"max_results": 5}'
```

On success the script prints the tool's `data` (the tool's own JSON) and exits 0.

On failure it prints a sentence to stderr and **exits non-zero**. The wire contract behind that:

- The request field is `tool_slug` (`tool` is accepted as an alias for older clients; send
  `tool_slug`).
- A tool that fails answers **non-2xx**, normally `502`, with `detail` naming the tool and the
  upstream status — for example
  `GMAIL_SEND_EMAIL failed upstream (HTTP 404): Not Found`.
- A genuine Composio refusal keeps Composio's status and message rather than becoming a 409.
- An unknown tool slug answers `409` and says the slug and where to list its toolkit's tools:
  `no tool named \`GMAIL_TYPO\` was found; list this toolkit's tools with GET /v1/integrations/gmail/tools`.
- `successful: true` stays `200` with `{data, error, successful, log_id}`.

Never read a `200` alone as success: honour `successful`. The script does, so a tool that failed is
never printed as a `null` result.

## Choosing an account

The account is required whenever a service has more than one. An unqualified `run` with two Gmails
is refused, with a sentence naming the candidates:

```
GMAIL_FETCH_EMAILS can use more than one connected account; pass account_id as one of: acc_work_1111 (work), acc_home_2222 (personal)
```

Pass the id or the label (`--account work`). A wrong id says the id back (masked) and lists the
accepted accounts for that service; it no longer looks like an unknown tool. If the owner says "my
mail" and there are two accounts, ask which — do not choose for them.

## If the service the owner wants is not connected

```bash
@@BIN@@/dune_integrations.py connect googlecalendar
```

It prints a link for **the owner** to open and approve, then waits until the connection appears.
Give them the link and let them finish; do not try to sign in yourself.

## Rules

- Reading is fine; **writing needs care**. Sending mail, deleting, moving, creating events, opening
  issues or deploying on the owner's behalf: say what you are about to do first, and do it only for
  what they asked.
- One action at a time. Do not batch "tidy the inbox" into deletions.
- Never put a token, a password or a connection link in a file, a commit, or a message to anyone else.
- The connection belongs to the owner, not to you. If a tool reports the account is not connected,
  that is theirs to fix — point them at Settings → Integrations rather than retrying.
- The service is at @@API@@; the script sends the local bearer from `$DUNED_LOCAL_TOKEN`, or from
  @@TOKEN_FILE@@ when that is unset. If it is unreachable or answers 401, say so; do not attempt
  another route to the data.
