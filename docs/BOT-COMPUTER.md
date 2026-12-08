# The bot's computer: a desktop, and a Chromium on it

A bot on a Dunebot host has a computer of its own: a real X screen with a panel, a wallpaper, icons, a
terminal — and a real windowed **Chromium** on it that the bot drives through `duned`, not through a
shell script. This document is what that computer is, every route that drives it, and what it does and
does not do about sites that dislike automation.

It is not the same thing as two neighbours, and the names now say so:

| this | is | not |
| --- | --- | --- |
| **the bot's computer** (this document) | the X screen on *this host* (`display_host.rs`, `desktop.rs`) and the Chromium on it (`bot_browser.rs`) | — |
| `bot-computer` (the bundled skill) | the same shared screen, described for a bot: wake it, then drive the Chromium on it | a second, per-bot screen |
| `/v1/browser/*` (`browser.rs`) | the **sign-in extension**'s socket on `DUNED_BROWSER_PORT` (8790), loopback only, unauthenticated, filled by a credential card | the bot's browser |
| *Computer use on your own Mac* (`APPS.md`) | the owner's Mac, over one outbound socket | the host's own screen |

## The desktop: what a start actually runs

`POST /v1/display/start` (or the first `navigate`) brings up, on a display of its own (`:90`–`:139`),
`Xvfb` and `x11vnc`, then the desktop:

| piece | binary | Alpine package | what it is |
| --- | --- | --- | --- |
| window manager + root menu | `openbox` | `openbox` | decorations, focus, right-click menu (Terminal, Files, Browser) |
| panel | `tint2` | `tint2` | launcher icons, window list, clock (`%H:%M`) |
| desktop icons + wallpaper | `pcmanfm` | `pcmanfm` | draws the three `.desktop` icons and the wallpaper |
| terminal | `lxterminal` | `lxterminal` | opened from the panel, the menu, or `…/desktop/launch` |
| wallpaper setter | `xwallpaper` | `xwallpaper` | paints the root window before the panel is up |
| window list / focus | `xprop`, `xwininfo`, `xdotool` | `xprop`, `xwininfo`, `xdotool` | what `…/desktop/windows` and `…/desktop/focus` run (the EWMH client list, each title and geometry, activation) |

`fluxbox` is gone. It was a window manager with a `Workspace 1` pill and nothing else, which is what
the owner saw as "a blank grey screen".

**Everything it reads is embedded in the binary**: `duned/assets/desktop/wallpaper.png` (1440×900,
sand on dusk, 71 KB), `start.html`, and the three panel icons. They are written to
`<state>/display/desktop/<bot>/` at every start, so nothing is fetched and the same desktop appears on
a host with no network. Each bot's session files are its own — `openbox/`, `tint2/`, `pcmanfm/`,
`Desktop/` — and its children run with `XDG_CONFIG_HOME` pointing there, so one bot cannot inherit
another's (or the owner's) desktop settings.

Logs: `<state>/display/desktop.<component>.log` per bot.

**Fallbacks, stated:** a start fails only when no window manager can be started (openbox, then
fluxbox). The panel, the icons and the wallpaper are best effort — a screen with a WM and no panel is
still usable, and a start that refused because `tint2` was missing would be worse than the grey
rectangle it replaces. `GET /v1/bots/{bot}/browser` reports what actually came up.

The refusal, when the image has none of it:

> this host has no desktop: openbox and tint2 are not installed — install the desktop packages
> (`apk add openbox tint2 pcmanfm lxterminal xwallpaper xprop xwininfo xdotool` on Alpine,
> `apt-get install openbox tint2 pcmanfm lxterminal xwallpaper x11-utils xdotool` on Debian) and restart duned

## The browser: what is baked in, and how it is driven

`chromium` is installed in the published image. One instance per bot,
on that bot's own screen, with:

| flag | why |
| --- | --- |
| `--user-data-dir=<state>/display/browser/<bot>.profile` | one profile per bot: a login in one is not another's |
| `--remote-debugging-port=<9222–9281>` + `--remote-debugging-address=127.0.0.1` | CDP on loopback. CDP has no authentication, so the bind is the whole access control |
| `--no-first-run --no-default-browser-check` | no first-run tab and no "set as default" bar over the page |
| `--disable-dev-shm-usage` | the container's `/dev/shm` is 64 MB; without this a page with images crashes |
| `--window-size=1160,720 --window-position=60,40` | a window inset from the screen, so the panel stays visible in a frame |
| `--disable-blink-features=AutomationControlled` | see *Looking like a browser* below |
| `--lang=<host locale>` | the locale the machine actually runs |
| `--no-sandbox` | the container is the sandbox: the image's user is unprivileged and has no user namespace |
| `--disable-gpu` | Xvfb has no GPU; this stops a GPU process crashing in a loop |
| `--load-extension=<state>/extension/dune-signin-<version>-p<port>` + `--disable-extensions-except=<same>` | the sign-in extension, loaded by construction (see below) |
| `file://…/desktop/<bot>/start.html` | a start page that renders with no network |

### The sign-in extension

A login card fills the page through the extension in `browser-extension/`, not through a model: the
host sends the values over `DUNED_BROWSER_PORT`, the extension types them, and nothing it handles
comes back. Three properties make that true, and each is owned by one place:

* **installed** — `deploy/docker/Dockerfile.full` copies the extension to
  `/opt/dune-extension/dune-signin-<version>`, reading the version from its own `manifest.json`. One
  directory per version, because Chrome binds an **unpacked** extension to its path: new files in
  an old directory are never loaded.
* **loaded** — `duned/src/browser_extension.rs` stages a copy under `<state>/extension/` and
  `bot_browser.rs` adds the two flags above. A browser started without them has no sign-in ability,
  however well the extension is installed.
* **dialing the right port** — the staged copy's `BRIDGE_URL` line is rewritten to this host's
  `DUNED_BROWSER_PORT` (8790 unless configured). The source's literal is only the default; the copy
  always agrees with the port the daemon actually serves.

`GET /v1/bots/{bot}/browser` reports both halves: `extension.running` (the version and directory
this process was launched with) and `extension.installed` (what the next start would load). A host
without the extension — an image that is not `full` — says `installed: false` rather than a browser
quietly lacking half its job.

Then, over CDP, before the first navigation: `Page.addScriptToEvaluateOnNewDocument` (the identity
shim), `Emulation.setTimezoneOverride` (the host's `/etc/timezone`, or `DUNE_BROWSER_TIMEZONE`),
`Emulation.setLocaleOverride` (the host's `LANG`, or `DUNE_BROWSER_LOCALE`).

The client is `duned/src/cdp.rs`: a hand-written HTTP + WebSocket client over a `TcpStream`, the same
discipline as `rfb.rs`. **No Node, no puppeteer, no driver crate** — `Tests/test_rust_first.py` and
`Tests/test_bot_desktop_and_browser.py` both refuse one.

## The routes

All on the daemon's main port, all device-authenticated (`require_device`, the same bearer as every
other `/v1` route: `Authorization: Bearer $(cat <state>/local.token)`), all answered only for
`display_backend = host`. `{bot}` is the bot's name (`basename $(dirname $HOME)` inside its harness).

| route | body | answer |
| --- | --- | --- |
| `GET /v1/bots/{bot}/browser` | — | `{bot, running, installed, blocker, port, display, window:{width,height}, profileDir, prepared, targets:[{id,type,title,url}], startPage}` |
| `GET /v1/bots/{bot}/browser/tabs` | — | `{bot, tabs:[{id,type,title,url}]}` |
| `POST /v1/bots/{bot}/browser/navigate` | `{url, start?}` | `{bot, url, title, readyState, targetId, window}` |
| `POST /v1/bots/{bot}/browser/screenshot` (also `GET`) | — | `{bot, dataUrl, width, height, bytes}` |
| `POST /v1/bots/{bot}/browser/click` | `{x, y, button?}` | `{bot, clicked:{x,y,button}, viewport:{width,height}}` |
| `POST /v1/bots/{bot}/browser/type` | `{text}` | `{bot, typed, focused:{tag,name}}` |
| `POST /v1/bots/{bot}/browser/keys` | `{combo}` | `{bot, combo, events}` |
| `POST /v1/bots/{bot}/browser/eval` | `{expression}` | `{bot, value}` |
| `POST /v1/bots/{bot}/browser/fill` | `{selector?\|role?, item, field}` | `{bot, filled, target:{tag,name,type}, item, field, valueReturned:false}` |
| `GET /v1/bots/{bot}/desktop/windows` | — | `{bot, count, windows:[{id, desktop, pid, x, y, width, height, title}]}` (`xprop -root _NET_CLIENT_LIST` + `xwininfo` per window) |
| `POST /v1/bots/{bot}/desktop/launch` | `{app, args?, command?}` | `{bot, launched, binary, pid, args}` |
| `POST /v1/bots/{bot}/desktop/focus` | `{id}` | `{bot, focused, title, pid}` |

Details that matter in use:

- **`navigate` starts the browser** if it is not running, and waits for `document.readyState ===
  "complete"` (15 s). A page that never completes answers with the state it reached rather than failing.
- **`click` takes viewport coordinates** — `(0,0)` is the top-left of the page, not of the screen — and
  a point outside the viewport is refused (`(9000, 10) is outside the 1160×693 page`) before anything
  is sent. Screen coordinates are `/v1/display/input`.
- **`screenshot` reports the PNG's own size**, read from its IHDR, so `width`/`height` cannot disagree
  with the image. It is the viewport, so it is slightly smaller than `--window-size` (the window's
  chrome is not in it).
- **`type` is `Input.insertText`** — one input event, what a paste is minus the clipboard; it reaches
  `contenteditable` and fires `input`, but no `keydown`. **`keys`** is for keystrokes (`ctrl+l`,
  `Enter`, `shift+Tab`, `F5`).
- **`eval` is `Runtime.evaluate` with `returnByValue` and `awaitPromise`**, so a promise can be awaited
  and the answer is JSON.
- **`desktop/launch` takes an app name from a fixed table** (`terminal`, `files`, `browser`), never a
  command line. `command` applies to `terminal` only and runs inside the new terminal window; `args`
  are appended as argv and never re-split. Opening and driving a window: `focus` it by the id
  `desktop/windows` returned, then use `/v1/display/input` (screen coordinates; `windows` gives the
  geometry).
- **`blocker`** in the status answer is the sentence to show the owner when the image has no Chromium:
  *"this host has no browser: chromium is not installed — install it (`apk add chromium` on Alpine,
  `apt-get install chromium` on Debian) and restart duned"*.

## Signing in: the host types the secret, the bot never sees it

```json
POST /v1/bots/atlas/browser/fill
{"role": "password", "item": "doctolib.de", "field": "password"}
→ 200 {"filled": true, "target": {"tag": "INPUT", "name": "password", "type": "password"},
       "item": "doctolib.de", "field": "password", "valueReturned": false}
```

- **The request carries a vault reference, not a value.** `item` is the vault item (a site, usually)
  and `field` the field inside it; they are joined with `secrets::name_for` — the same rule every
  credential card uses — so `{item:"doctolib.de", field:"password"}` resolves `doctolib.de/password`,
  the name the Vault pane lists. An `item` that already contains a `/` is taken as the full name.
- **The resolution happens in `duned`**, against its own secret store (`secrets.json`, mode 0600, the
  store `vault.rs` lists names from). There is no 1Password client in this repository, so the route
  does not claim one: a vault item here is an item in `<state>/secrets.json`, put there by a stored
  credential card. *(A host that fronts a 1Password-backed vault would have to implement that
  resolution; the route shape would not change, because it already takes a reference rather than a
  value.)*
- **Which field:** a `selector` (`"#password"`, JSON-quoted into the expression, so a selector cannot
  become an injection) or a `role` (`username`, `password`, `otp`) resolved by the same rules a browser
  autofill uses.
- **The value's path** is store → `Input.insertText`. Not the request, not the response, not the log,
  not the audit line (which records `browser.filled` with the *item*), not the bot's context.
- **A refusal names the item and the field** — never a value: *"no stored secret named
  doctolib.de/password — the item 'doctolib.de' has no field 'password'; ask the owner for a card that
  stores it (the bot never receives, types or prints the value)"*.

### The masking rule, stated and not silently applied

**Nothing is masked.** A screenshot is the screen, and a site that renders an input's value in clear
text would put that value into the picture, where a model reads it. Blurring it in the daemon would be
a lie about what the screen shows and would still leave the page readable through `eval`. So the rule
is about order and about reading:

> **Screenshot before you fill, never after.** Take the picture you need to find the button, fill, then
> screenshot the *result* page — not the form you just filled. **Never read a field's value back:**
> `eval` refuses expressions that read `.value` (also `["value"]`, `getAttribute("value")`,
> `.defaultValue`) for five minutes after a fill.

That `eval` guard is narrow and is described as such: it refuses the obvious read-back, and it cannot
stop a bot that takes a screenshot anyway. The skill says both things in the same words.

## Looking like a browser, honestly

The image is not headless. The browser is a windowed Chromium on an X screen, with the host's locale
and timezone, a normal UA (its own `Browser.getVersion` — nothing is rewritten unless it says
"Headless", which it does not), and `--disable-blink-features=AutomationControlled`. A
`Page.addScriptToEvaluateOnNewDocument` shim removes the documented simple tells: `navigator.webdriver`,
an empty `navigator.plugins`/`mimeTypes`, a missing `window.chrome.runtime`, and the `permissions.query`
mismatch that a headless build shows.

**What this achieves:** a site that only checks for automation flags, or that requires real JavaScript,
cookies and a real layout, treats this as the ordinary desktop browser it is. That is the case that
matters for a bot that was blocked on a plain fetch.

**What it does not achieve — said plainly:** it does **not** defeat a commercial anti-bot service.
Cloudflare, DataDome, PerimeterX and their peers fingerprint TLS, canvas, WebGL, fonts, timing and
behaviour; a small shim is not a match for them, and this code does not pretend to be undetectable.
When a page challenges, the honest answer is: say what the page said, show the screenshot, stop.
**A site's own terms still apply** to what a bot does here — this is a browser for the owner's own
accounts and the work the owner asked for, not a way around an access control.

## Measured, on the published image

These are the numbers from the build that shipped this (recorded in `deploy/docker/README.md` with the
rest of the image sizes); the run that produced them is described in the pull request.

| what | result |
| --- | --- |
| the first frame | a PNG of the whole screen: panel with clock and window list at the bottom, the sand-on-dusk wallpaper, and a Chromium window showing the start page |
| `navigate` to a real page | `200`, with the page's own `title` in the answer |
| `screenshot` | PNG whose width/height equal the page's `innerWidth`/`innerHeight` |
| `eval "document.title"` | the same title, as a JSON string |
| `click` + `type` | the page's state changed (the search field held the typed text) |

## Tests

- **Rust** (`duned/src/bot_browser/tests.rs`, `duned/src/desktop.rs`, `duned/src/cdp.rs`): every route
  against a *fake CDP server* — a `TcpListener` that answers `/json/list`, upgrades a WebSocket and
  replies to the DevTools methods — so the protocol, the parameters and the shapes are exercised
  without a browser in the suite; the refusal when Chromium is absent; the desktop's package table
  against the Dockerfile; the wallpaper being embedded; `wmctrl` parsing; key combos.
- **Python** (`Tests/test_bot_desktop_and_browser.py`): every route mounted and gated by
  `require_device`, the debugging port loopback-only and never published, no interpreter or driver in
  either image, the bundled skill present and listed by the directory `/v1/bots/{bot}/skills` reads,
  and the wallpaper a shipped asset rather than a fetch.
