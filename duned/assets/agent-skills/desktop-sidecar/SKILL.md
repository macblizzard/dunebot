---
name: desktop-sidecar
description: "Use when a bot reads or clicks a native app by element."
version: 1.0.0
metadata:
  dune:
    tags: [desktop, accessibility, at-spi, agent-desktop, native-apps, sidecar]
managed_by: dune-bridge
---

# The desktop sidecar: native apps, by element instead of by pixel

Your screen ([`bot-computer`](../bot-computer/SKILL.md)) is a picture and a browser on CDP. This is the
other half: a small service beside this host that reads a **real application's** accessibility tree —
roles, names, values, what can be done to each — and acts on one element by name. Use it when the thing
you must drive is a window, not a web page: a file dialog, a spreadsheet, a settings panel.

It only exists when the owner turned it on. Ask for it, do not assume:

```bash
TOKEN="$(cat @@TOKEN_FILE@@)"
BOT=$(basename "$(dirname "$HOME")")
api() { curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' "$@"; }

api "@@API@@/v1/bots/$BOT/desktop/health"
```

`200 {"ok":true,"agentDesktop":"1.4.0","display":":99","wm":true}` means it is there and ready.
`503 {"code":"desktop_unavailable", …}` means the owner has not installed it — **say that in one
sentence and stop**; do not try to install anything, and do not retry.

## The six calls

| call | what you get |
| --- | --- |
| `GET …/desktop/health` | `{ok, display, wm, agentDesktop}` — 200 only when the screen **and** the accessibility bus are up |
| `GET …/desktop/apps` | `{apps:[{name, pid, presentation}]}` — the applications actually running |
| `GET …/desktop/snapshot?app=NAME&compact=1` | the tree: `ref_id`, `role`, `name`, `value`, `available_actions` |
| `POST …/desktop/act` `{"ref":"@s1…:e62","action":"click"}` | one action on one element |
| `GET …/desktop/screenshot` | the whole screen as `image/png` |
| `GET …/desktop/windows` | the windows on your own screen, by title (the bot computer's own list) |

A snapshot is the only way to get a `ref`: they are minted per snapshot and **do not survive** a new
one. Take a snapshot, keep the refs in the same turn, act, then snapshot again to see what changed —
`states` on the element is how you confirm it (a checkbox gains `"checked"`).

## What works, measured, and what does not

Measured against `agent-desktop` 1.4.0 on a Chromium page in its default semantic mode:

- **`click` works.** It is delivered through the semantic API and the page's `states` change.
- **`focus` and `select` come back `POLICY_DENIED`**, and **`set-value` comes back
  `ACTION_NOT_SUPPORTED`** — no AT-SPI `SetValue` exists on a web field. Do not build a plan around
  them. To type into a web page, use the browser routes in `bot-computer` (CDP), not this sidecar.
- An unknown verb is refused by name: `unknown action "teleport": this sidecar maps click, set-value,
  focus, select`. The refusal is the list of what exists.
- Web pages are better served by CDP. Use this sidecar for **native** windows.

## Do not

- Do not put a password, token or code in an `act` call. Credentials are filled **host-side** through
  the sign-in skill, and never travel through you.
- Do not start, stop or restart the sidecar, and never `docker` anything: one sidecar serves this
  host's bots, and restarting it takes every one of them off it.
- Do not screenshot in a loop. One picture when you need to see something the tree cannot say.
