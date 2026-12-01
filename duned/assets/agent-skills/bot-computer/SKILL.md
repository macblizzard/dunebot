---
name: bot-computer
description: "Use when a bot must drive its own desktop and Chromium: screenshots, clicks, fills."
version: 1.0.0
metadata:
  dune:
    tags: [desktop, browser, chromium, cdp, screenshot, login, bot-computer]
managed_by: dune-bridge
---

# Your computer: a desktop, and a Chromium on it

You have a screen of your own on this host. It is a real X desktop — wallpaper, a panel with a clock
and a window list, a file manager, a terminal — with a real windowed Chromium on it. **You drive the
browser through this host's routes, not through a shell command**, and you read the whole desktop as a
picture with `/v1/display/thumbnail`.

Two addresses, both on this host only:

| what | value |
| --- | --- |
| the API | `@@API@@` |
| the bearer | the text in `@@TOKEN_FILE@@` |
| your bot name | `BOT=$(basename "$(dirname "$HOME")")` — your harness `HOME` is `/data/bots/<you>/harness` |

Every call below needs the bearer. Read it once per shell, never print it:

```bash
TOKEN="$(cat @@TOKEN_FILE@@)"
BOT=$(basename "$(dirname "$HOME")")
api() { curl -s -H "Authorization: Bearer $TOKEN" -H 'content-type: application/json' "$@"; }
```

## When to use this browser instead of a plain fetch

**Do not ask the owner whether to try the browser.** Go up this ladder yourself, in one turn, and say
what you did afterwards:

| rung | what | how |
| --- | --- | --- |
| 1 | plain fetch | `web_extract`, `curl`, a `.md`/`llms.txt` endpoint |
| 2 | **this browser** | the routes below — a real window, real JS, a real cookie jar |
| 3 | a login is needed | `POST …/browser/fill` with a vault item (§*Signing in*). Never ask for a password |
| 4 | still blocked (IP level, a captcha) | stop, and report what the page said **with the screenshot** |

Rung 2 is for: `403`s, Cloudflare/DataDome "enable JavaScript" interstitials, a JS-only shell with an
empty body, a page whose links only exist after hydration, a page that needs a click to reveal content.

## The routes

All of them are on `@@API@@`, all need the bearer, and all are answered only on this host.

```
GET  /v1/bots/{bot}/browser              status: running, window size, target list, blocker
GET  /v1/bots/{bot}/browser/tabs         the page targets
POST /v1/bots/{bot}/browser/navigate     {"url": "https://…"}        -> {url, title, readyState}
POST /v1/bots/{bot}/browser/screenshot                                -> {dataUrl, width, height}
POST /v1/bots/{bot}/browser/click        {"x": 120, "y": 340, "button": "left"}
POST /v1/bots/{bot}/browser/type         {"text": "hello"}
POST /v1/bots/{bot}/browser/keys         {"combo": "ctrl+l"}          ctrl/alt/shift/meta + a key
POST /v1/bots/{bot}/browser/eval         {"expression": "document.title"}   -> {"value": …}
POST /v1/bots/{bot}/browser/fill         {"selector": "#pw", "item": "site", "field": "password"}
GET  /v1/bots/{bot}/desktop/windows      every window: id, title, pid, geometry
POST /v1/bots/{bot}/desktop/launch       {"app": "terminal", "command": "ls -la ~"}
POST /v1/bots/{bot}/desktop/focus        {"id": "0x03a00007"}
```

`navigate` **starts the browser if it is not running**, so it is the right first call:

```bash
api -X POST -d '{"url":"https://example.com"}' "$API/v1/bots/$BOT/browser/navigate"
```

It waits for the load and answers with the page's own `title`, so a 200 with `"readyState":"complete"`
is already proof you are on the page. A page that never finishes (a stream, a beacon) answers with the
state it reached — treat that as "look at a screenshot", not as failure.

### The loop: screenshot, look, act, screenshot again

`click` takes **page coordinates** — the browser viewport, `(0,0)` at the top-left of the page you can
see in a screenshot. They are not screen coordinates; `/v1/display/input` is the screen.

```bash
api -X POST "$API/v1/bots/$BOT/browser/screenshot" > /tmp/shot.json
# decode dataUrl to a PNG, look at it, decide where to click
api -X POST -d '{"x":118,"y":342,"button":"left"}' "$API/v1/bots/$BOT/browser/click"
api -X POST "$API/v1/bots/$BOT/browser/screenshot" > /tmp/after.json
```

Rules that keep this honest:

- **Screenshot before every click**, and read the answer: the image's `width`/`height` is the page's
  viewport, and a click outside it is refused (`outside the 1160×693 page`) rather than clamped.
- **Never click blind.** If the screenshot does not show what you expect, the page is not ready: take
  another one in a second rather than clicking twice.
- **If the element is below the fold, scroll it into view first.** `click` refuses a point outside the
  visible page (`(569, 719) is outside the 1137×577 page`), which is correct — a click that lands
  nowhere is worse. Scroll and re-read the rect in one expression:

  ```javascript
  (() => { const a = document.querySelector('#next');
           a.scrollIntoView({block: 'center'});
           const r = a.getBoundingClientRect();
           return [Math.round(r.x + r.width / 2), Math.round(r.y + r.height / 2)]; })()
  ```

  That is also how you get a coordinate at all: `getBoundingClientRect()` is the page's own answer to
  "where is it", and the answer above is exactly what `click` takes.
- **Read text with `eval`, not with a screenshot.** `{"expression":"document.body.innerText"}` returns
  the page's text as JSON; that is what you summarise. A screenshot is for *where to click* and for the
  artefact you show the owner.
- **Wait by asking, not by guessing.** After `navigate`, `document.readyState` is `complete`. For a page
  that fills itself in later, poll one expression (`document.querySelectorAll('a').length`) and stop as
  soon as it changes.

## Signing in: the host types the password, you never see it

**This is the rule, and it is not negotiable:** you do not ask the owner for a password, you do not
print one, you do not read one back, and you never put one in a message. The host reads it from its own
vault and types it into the page.

```bash
# which field: a selector, or a role (username | password | otp)
api -X POST -d '{"role":"password","item":"doctolib.de","field":"password"}' \
    "$API/v1/bots/$BOT/browser/fill"
# -> {"filled":true,"target":{"tag":"INPUT","type":"password"},"item":"doctolib.de","field":"password","valueReturned":false}
```

- `item` + `field` **name** a vault entry (`doctolib.de/password`); the value is never in the request, the
  answer, the log either. A refusal names the item and the field (`no stored secret named
  doctolib.de/password`) and nothing else.
- If the item is missing, the answer says so. That is the moment to send the owner a **credential card**
  (the `signin` skill) — not to ask for the password in chat. A card created with `store: true` is what
  puts an item in the vault in the first place: its answer is saved as `<site>/<field>`, and the card
  keeps the name, never the value.
- **Screenshot BEFORE you fill, never after.** Nothing is masked or blurred: a site that echoes what it
  was given would put the value in the picture, and a picture is text to a model. Take the screenshot
  you need to find the button first, fill, click submit, and screenshot the *result* page.
- **Do not read a field's value back.** `eval` refuses expressions that read `.value` for five minutes
  after a fill — that guard exists because the secret must not reach your context. Do not work around
  it; if you need to know whether the login worked, look at the page (`document.title`, the error text,
  a screenshot of the result).

## The rest of the desktop

```bash
api "$API/v1/bots/$BOT/desktop/windows"
# {"count":3,"windows":[{"id":"0x03a00007","title":"…","pid":4242,"x":60,"y":40,"width":1160,"height":720}, …]}

api -X POST -d '{"app":"terminal","command":"df -h /data"}' "$API/v1/bots/$BOT/desktop/launch"
api -X POST -d '{"app":"files"}' "$API/v1/bots/$BOT/desktop/launch"
api -X POST -d '{"id":"0x03a00007"}' "$API/v1/bots/$BOT/desktop/focus"
```

`app` is one of `terminal`, `files`, `browser` — a name from a fixed table, not a command line. `command`
only applies to `terminal` (it runs inside the new terminal window), and `files` opens on your home when
no path is given. **To open a window and drive it**, focus it and then use `/v1/display/input` for the
pointer and keys — those are screen coordinates, and `desktop/windows` gives each window's geometry.

`GET /v1/display/thumbnail` is the whole desktop as a PNG data URL: the proof that a window landed where
you think it did, and what to show the owner when they ask "what is on your screen".

## What this browser is, and what it is not

It is an ordinary windowed Chromium on an X screen, with your locale and timezone, without the
`--headless` flag, with `navigator.webdriver` and the other simple headless tells removed. That is
enough for a site that only checks for automation flags, and it is why a page that blocks a plain fetch
usually works here.

It is **not** an anti-bot bypass. A service that fingerprints TLS, canvas, fonts or mouse behaviour
(Cloudflare, DataDome, PerimeterX and the like) will still challenge or block this browser, and this host
does not pretend otherwise. When that happens: stop at rung 4, say exactly what the page said, and show
the screenshot. A site's own terms still apply to what you do here — do not use this to get around an
access control the owner has not asked you to cross.

## When something is wrong

| answer | what it means | what to do |
| --- | --- | --- |
| `409` with `this host has no browser: chromium is not installed …` | the image was built without Chromium | report it; the owner installs it (`apk add chromium`) and restarts |
| `409` with `… screen is not running` | the desktop is asleep | `POST /v1/display/start` first |
| `409` with `… another backend (engine or container)` | this host serves its screen elsewhere, so there is no browser for it | say so; do not retry |
| `422` with `nothing matched selector …` | the page is not the one you thought, or the field is in an iframe | screenshot, re-read the page |
| `401 missing bearer token` | `$TOKEN` was empty | re-read `@@TOKEN_FILE@@`; never paste the token anywhere |
