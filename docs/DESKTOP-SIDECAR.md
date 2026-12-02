# The desktop sidecar

A bot that can only take screenshots is a bot reading a picture of a form. This sidecar gives a bot
the **accessibility tree** instead: roles, names, values and `ref_id`s it can act on, from a real X
desktop (Xvfb + openbox + Chromium) in its own container.

```text
duned  ──HTTP──▶  dunebot-desktop:8791  ──subprocess──▶  agent-desktop 1.4.0
                                                    └──▶  Xvfb :99 · openbox · Chromium · at-spi
```

Two containers, one bridge network, one bearer. `duned` proxies five routes; the desktop's port is
never published.

## Run it

```sh
export DESKTOPD_TOKEN="$(openssl rand -hex 24)"
docker compose -f deploy/docker/docker-compose.desktop.yml up -d --build
curl -s -H "Authorization: Bearer $DESKTOPD_TOKEN" \
  http://127.0.0.1:8788/v1/bots/default/desktop/health
```

Or build the image alone:

```sh
docker build -f deploy/docker/Dockerfile.desktop -t dunebot-desktop:1.4.0 .
docker run -d --name desktop -e DESKTOPD_TOKEN=… -p 127.0.0.1:8791:8791 dunebot-desktop:1.4.0
```

## The routes, and what each is for

| route (through `duned`) | sidecar | what it answers |
| --- | --- | --- |
| `GET /v1/bots/{bot}/desktop/health` | `GET /health` | `{ok, display, agentDesktop, wm}` — 200 only when X, the WM **and** the a11y bus are up |
| `GET /v1/bots/{bot}/desktop/apps` | `GET /apps` | `agent-desktop list-apps`, verbatim |
| `GET /v1/bots/{bot}/desktop/snapshot?app=&skeleton=&compact=` | `GET /snapshot` | the AT-SPI tree with `ref_id`/`role`/`name`/`value`/`available_actions` |
| `POST /v1/bots/{bot}/desktop/act` `{ref, action, value?}` | `POST /act` | `click`, `set-value`, `focus`, `select` |
| `GET /v1/bots/{bot}/desktop/screenshot` | `GET /screenshot` | `image/png` of the root window (`import -window root`) |

The sidecar also has `POST /start {profile}`, which starts the session for one bot's Chromium profile
and returns when `agent-desktop status` says `granted`. Reads call it themselves, so the first
snapshot after a `docker start` waits instead of failing once.

### The loop a bot actually runs

1. `snapshot?compact=1` → find the element by `role` + `name`, keep its `ref_id`.
2. `act {ref, action}` → the CLI maps it to `click`/`set-value`/`focus`/`select`.
3. `snapshot` again → read the change (a `checked` state, a new `value`, a new tree).

Refs belong to one snapshot: every snapshot mints a new id, so a ref from an older answer is stale by
design. Act on what the latest snapshot returned.

## Why it is a second image

`agent-desktop`'s Linux release is `x86_64-unknown-linux-gnu` — **glibc** — and Chromium's packages
are built against the distro's libc and fonts. The `duned` image is Alpine/musl on purpose. Merging
them would mean a musl build nobody publishes, or moving the daemon and every harness path to a
1.2 GB Debian base. The cost of splitting is one HTTP hop.

## What a bot cannot do yet

Measured on this image, not guessed. **Of the four verbs, only `click` works on a Chromium page in
the CLI's default semantic mode.** The other three are refused by `agent-desktop`'s own interaction
policy, not by anything this sidecar invented — the responses are the CLI's, forwarded verbatim:

* **`focus` and `select` answer `POLICY_DENIED`.** "focus takes key focus or raises a window, which
  the interaction policy does not allow" — a semantic action that would steal focus is refused
  unless the CLI is run with `--headed`. This sidecar does not pass `--headed`: it synthesises input
  and may take the foreground, which is a decision for the owner, not a default. Measured on a
  `<select>`: `select` → 502 with `POLICY_DENIED`; the combobox was unchanged afterwards.
* **`set-value` on a Chromium page field answers `ACTION_NOT_SUPPORTED`.** A web `textfield` carries
  no AT-SPI `SetValue` ("supported_action (SetValue is not available)"), so a bot can *read* a
  field's value but not fill it. Where the toolkit publishes `SetValue` (native GTK entries) the
  verb works.
* **No `type`.** There is no key-injection verb on this surface at all, so typing text into a page
  is not possible — that is `--headed` territory too.
* **Physical input.** No drag, no mouse coordinates, no double-click, no key combos.
* **A screenshot of one window.** `/screenshot` is the whole root display; there is no per-window
  crop and no text extraction from pixels.
* **More than one browser at a time.** The sidecar keeps one browser: one Chromium, one display. A
  second bot's profile switches the browser (it restarts with the other profile), so a conversation
  that alternates between two bots on one sidecar pays a browser start each time.
* **Waiting for an element.** The CLI has `--wait-for`/`--wait-for-gone`; these routes do not expose
  them, so a caller polls `snapshot` itself.
* **Opening a page.** There is no navigate route: the browser opens `DESKTOPD_START_URL` and stays
  there. Changing page is a container restart with a different `DESKTOPD_START_URL` (or the existing
  host-side `bot_browser` routes, which drive a *different* Chromium).
* **Acting on an unproven snapshot.** A snapshot that reports `identity_unproven: true` (the
  whole-window read was cut short) produces refs the CLI refuses to re-identify: `act` then answers
  `AMBIGUOUS_TARGET ("Saved ref was not proven unique within the snapshot budget")`. Check
  `complete`/`identity_unproven` in the snapshot before acting, or retake it.
* **Anything authenticated.** The desktop has no password store: it is a browser and a window
  manager. Credentials stay in `duned`'s vault and reach a page through the existing fill route, never
  through this image.

## What was measured, and where it lives

* `Tests/test_desktop_sidecar.py` pins the image name and tag, the sha256 pins, the token
  requirement, the 503-with-reason path, the absence of any interpreter in the desktop image, and
  that the action list is the CLI's own four verbs.
* `duned/src/bin/desktopd/*` unit tests cover the argv mapping, the refusal for an unknown action,
  the bearer gate on every route, and the profile-name rule.
* `duned/src/desktop_sidecar.rs` tests cover the 503 sentence, the forwarded URL, and that the
  bearer reaches the sidecar — against a real stub server.
