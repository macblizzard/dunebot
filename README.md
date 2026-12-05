<p align="center">
  <img src="docs/media/shots/mac-chat.webp" alt="Dunebot for macOS: the bot sidebar beside a conversation" width="1000">
</p>

<p align="center">
  <b>A dune with a face. Ember eyes double as the status light.</b><br>
  A native iOS and macOS client for the agent engine on your own machine —<br>
  your bots, your hardware, your network. No account, no cloud in the middle.
</p>

<p align="center">
  <a href="../../actions/workflows/ci.yml"><img alt="CI" src="https://github.com/macblizzard/dunebot/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Platforms" src="https://img.shields.io/badge/platforms-iOS%2017%2B%20%7C%20macOS%2014%2B-black">
  <img alt="License" src="https://img.shields.io/badge/license-MIT-black">
  <a href="../../releases/latest"><img alt="Latest release" src="https://img.shields.io/github/v/release/macblizzard/dunebot?color=black"></a>
</p>

---

Dunebot is two apps and one small host service. The apps give you the agent you already run as
something you can hold: a bot list as the home screen, one endless conversation per bot, group chats,
approvals, voice, attachments — and, on the Mac, a computer a bot can use when you say so. The host
service, `duned`, is the only thing that has to run beside the engine: it signs devices in, mints
short-lived tickets, relays the engine's WebSocket and serves the apps' `/v1` API.

Nothing leaves your network. There is no Dunebot server, no Dunebot account and no telemetry: the
apps dial `duned` directly over HTTPS on your tailnet.

The identity is one shape — a dune that is also a head, with two ember eyes that double as the status
light: idle warm, thinking hotter, blocked red, done pale. The palette, type, motion and voice rules
are in [`docs/brand/brand.md`](docs/brand/brand.md); how to apply them without breaking the mark is in
[`docs/BRAND.md`](docs/BRAND.md).

## Quick start

**1. On your host** (Linux or macOS, root, with the engine already running):

```bash
curl -fsSL https://github.com/macblizzard/dunebot/releases/latest/download/install.sh | sudo sh
sudo duned user add mo   # prompts twice, echo off — the first (and only) way in
```

The installer downloads the `duned` binary for this platform, checks its published SHA-256, installs
it under `/opt/dune/bin`, creates `/var/lib/duned`, writes `/etc/dune/duned.env`, installs the
systemd unit (or prints the launchd commands), puts the `dune-genui` plugin into your engine's plugin
directory, and publishes the service on your tailnet with `tailscale serve`. `--from-source` builds with cargo instead. Details and every flag:
[`docs/INSTALL.md`](docs/INSTALL.md).

**2. On your phone or Mac**: install the app ([iOS](docs/APPS.md#ios) · [macOS](docs/APPS.md#macos)),
then sign in with this host's tailnet name, the username and the password you just set. There is no
pairing code. For AltStore/SideStore, add the source
`https://github.com/macblizzard/dunebot/releases/latest/download/altstore.json`.

That is the whole setup. `duned` listens on `127.0.0.1:8788` only, and `tailscale serve` gives it a
real certificate reachable only from your tailnet. The engine it relays to must be started with
`serve --isolated`: one gateway per engine home.

**Prefer a container?** There is one plain Docker image for **amd64** and **arm64** (Linux, macOS,
Windows), in a `slim` flavour (the daemon alone: 19 MB on disk, 4.8 MB to pull, no shell, no Python, no Node) and a `full` one
that also carries the `opencode` harness so a bot runs with nothing on the host:

```sh
cd deploy/docker && docker compose up -d && docker exec -it duned duned user add mo
```

Install notes, where state lives, backups and the size table: [`deploy/docker/README.md`](deploy/docker/README.md).

### Rather hand it to your agent?

Paste this into whatever agent has a root shell on your host:

> Set up a Dunebot host on this machine. The repo is <https://github.com/macblizzard/dunebot>; read
> `docs/FOR-AGENTS.md` and follow it exactly: install duned, verify `/v1/health` answers on both
> loopback and the tailnet URL, create the first account with `duned user add`, then give me the username, the password prompt and the iOS/macOS install links. Don't
> change anything else on this host, and don't bind duned to a public interface.

[`docs/FOR-AGENTS.md`](docs/FOR-AGENTS.md) is a runbook written for an executor, not a reader: state
detection, the install command, two hard verification gates, the account handoff, the rules that keep
a host intact, and a symptom→cause→fix table for the failures that actually happen. [`llms.txt`](llms.txt)
has the same facts in the flat format documentation ingesters look for.

### Documentation site

The same material, laid out for reading: **<https://macblizzard.github.io/dunebot/docs/>** — install,
the apps, computer use, the agent runbook, troubleshooting, the threat model and a reference page, with
search. It is generated from this directory by `Tools/site/build_docs.py`, so the files here remain the
authority; rebuild it with:

```bash
python3 Tools/site/build_docs.py <the docs/ directory of the gh-pages branch>
```

## Screenshots

> **The shots show an earlier build.** The bot faces here are the flat pre-glass look; since 0.1.685 a
> glass face lets the page behind it show through and adds its own colour on top — see
> [`docs/APPS.md`](docs/APPS.md). Regenerating them needs a built app on a Mac, so they are left as shot.

<p align="center">
  <img src="docs/media/shots/bots-list.webp" alt="The bot list on iPhone, with one bot pinned" width="196">
  <img src="docs/media/shots/chat-table.webp" alt="A reply rendered as a markdown table" width="196">
  <img src="docs/media/shots/chat-tools.webp" alt="Folded tool runs with an open reasoning section" width="196">
  <img src="docs/media/shots/bot-settings.webp" alt="Per-bot settings: computer, model, skills, routines, memory" width="196">
</p>
<p align="center"><sub>Bot list · a markdown answer · folded tool runs · per-bot settings — iPhone</sub></p>

<p align="center">
  <img src="docs/media/shots/mac-table.webp" alt="Dunebot for macOS showing a wide table of node versions across the fleet" width="900">
</p>
<p align="center"><sub>The Mac window gives a wide answer the room it needs.</sub></p>

<p align="center">
  <img src="docs/media/shots/ios-light-themes.webp" alt="The Parchment light theme on iPhone" width="196">
  <img src="docs/media/shots/mac-light-connection.webp" alt="The Parchment light theme on macOS, showing the Connection settings" width="620">
</p>
<p align="center"><sub>The light theme, <b>Parchment</b>, on both apps.</sub></p>

## What it does

| | |
|---|---|
| **Desktop pets** | A bot's own picture, on your Mac's desktop, with no window or frame around it — it bobs, blinks and wanders, drags anywhere and remembers the screen, answers a question in a frosted balloon, and hops with a badge when a reply lands while Dunebot is minimised. It is the reason to keep the Mac app on the desktop rather than in the Dock: the bot is simply there. |
| **A bot's own face** | Any bot can wear a generated face instead of a picture: an **Avatar** tab in its settings with twelve presets (and a **Random** button that picks a shape, a material and a colour in one press), a box for an [open-bot-avatar](https://github.com/DominikScholz/open-bot-avatar) definition (MIT, by Dominik Scholz), colour and eye placement you nudge against a live preview, and a body that is flat, glass, matte or metal. It draws in the bot list, the chat header and as the desktop pet — and the pet says what the bot is doing in one word underneath it. |
| **Rebindable keyboard shortcuts** | Settings ▸ **Shortcuts** on the Mac is one list of every key the app answers to — Navigation, Conversation, Message, Window — each row re-recordable (Escape cancels, ⌫ clears it), with a per-row reset and Restore Defaults. A combination another action owns is refused and named; macOS's own ⌘Q, ⌘W and ⌘, cannot be taken; a rebind applies live, no relaunch. Mac-only — a phone has no hardware keyboard to bind. |
| **Bots first** | The home screen is your bots. Each opens one endless conversation — no session list to manage. |
| **Group chats** | Several bots in one room, with tables, code and quotes rendered, per-message read-aloud, copy, reply and reactions. A room is renamed from its row, on either device. |
| **Reactions that follow you** | One emoji per message, kept by the host — react on the Mac and the phone shows it. Signed out, both apps still work locally. |
| **Pictures** | An image in a reply opens with every other image on that message: swipe on the phone, arrow keys or chevrons on the Mac, and a swipe down puts it away. |
| **Excel, Word and PDF** | Attach a spreadsheet, a Word document or a PDF and the bot reads what is in it — sheets by name, tables flattened row by row, PDF pages in order, with a stated limit and a log line when a file is too big to include whole. A file a bot writes comes back as a row in the reply: press it and it opens, Quick Look on the Mac and the share sheet on the phone. |
| **Approvals in the app** | Tool approvals arrive as cards you can accept or reject, with the payload visible before you decide. |
| **Agent cards** | A bot can draw an approval, a task with live status, or an email draft as a native card instead of prose. A draft is a form on arrival — edit the recipient, subject and body, then Send or Discard. |
| **The Mac as a computer** | Full-screen computer use: a paired Mac runs commands, clicks, types and shares a workspace, with one sorted queue and a per-grant status row. |
| **Sign-in cards** | When a bot needs a password, it raises a card naming the site and fields; the value goes to the page and never to the model, the transcript or a log. |
| **Integrations** | Eight services through your own Composio key — Gmail, Calendar, Drive, Docs, Sheets, Maps, Cloudflare, Vercel — with several accounts per service, each named. |
| **A turn on the lock screen** | While a bot works, an iPhone shows the turn as a Live Activity — lock screen and Dynamic Island — and holds the card with the reply's first line when it ends. |
| **Routines and notes** | A bot's scheduled jobs and notes are readable and editable from the app, not just from a shell. |
| **Backup, import and export** | Export every bot's soul, memory, notes and routines as one file; restore additively on another host, or import bots from another platform. |
| **Voice both ways** | Dictate a prompt, have a reply read aloud — through the host's STT/TTS so it works with the ringer switch off. |

## How it works

```
 ┌──────────────┐   HTTPS (tailscale serve, real cert)   ┌────────────────┐
 │  iOS / macOS │ ─────────────────────────────────────► │     duned      │  127.0.0.1:8788
 │ Dunebot app  │   device ticket, single use, 30 s      │    Rust + WS   │  (+ 8790 browsers)
 └──────────────┘ ◄───────────────────────────────────── └───────┬────────┘
                                                                  │ ws://127.0.0.1:9121/api/ws
                                                          ┌───────▼────────┐
                                                          │  agent engine  │
                                                          │  (your agents) │
                                                          └────────────────┘
```

The app never talks to the engine directly. `duned` relays the engine's JSON-RPC WebSocket and adds only
what a client needs: pairing, per-device credentials, attachments, generated-UI cards and voice. Details: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

## Security posture

- `duned` binds `127.0.0.1` (API on `8788`, browser channel on `8790`) and refuses any other bind. The only way in is `tailscale serve`, which terminates TLS with a
  real certificate — no public listener, no self-signed certificate, no port forward.
- Writes into a bot's conversation are refused when a proxy header (`forwarded`, `x-forwarded-for`,
  `x-real-ip`, `tailscale-user-login`) is present, so a tailnet peer cannot act as if it were the
  host. Pairing codes are minted only for a loopback peer and redeemed once; the service refuses any
  bind but loopback, so there is no proxied path to reach that route at all.
- Pairing is a short numeric code minted on the host, redeemed once for a device key pair. Every
  request carries a single-use 30-second bearer ticket; a leaked log is worthless.
- Devices are individually revocable, and revoking one does not disturb the others.
- The apps store their private key in the Keychain; nothing is written to `UserDefaults`. An unsigned
  Mac build has no keychain entitlement, so it also keeps the same item in a `0600` file under
  `~/Library/Application Support/Dunebot/` (excluded from backups) — Settings → Host says which tier
  holds it.

Read [`SECURITY.md`](SECURITY.md) for the threat model and how to report a problem.

## Requirements

- **A host already running the engine**, with an engine home whose `profiles/` directory is readable —
  the directory the engine already uses for this install. Dunebot reads that directory; it does not
  create it.
- **Linux with systemd, or macOS with launchd**, and `sudo` either way: the installer writes `/opt`,
  `/etc` and `/var/lib`. `duned` must run as the engine's owner.
- **Tailscale, recommended but optional.** It gives the service a certificate and a tailnet address.
  Without it `duned` is reachable only from the host itself — enough to verify, not enough to pair
  a phone.
- **One gateway per engine home.** Run the engine for this home with `serve --isolated`;
  `duned --gateway-check` exits `75` if another gateway already owns it.
- iOS 17+ or macOS 14+.
- No Apple developer account is needed to *run* it — see [`docs/APPS.md`](docs/APPS.md) for the
  sideload path and its re-signing caveat.

## Documentation

| | |
|---|---|
| [`docs/BRAND.md`](docs/BRAND.md) | The mark in practice: clear space, the four eye states, and what never to draw |
| [`docs/brand/brand.md`](docs/brand/brand.md) | The brand guide: palette, type, motion, voice, assets |
| [`docs/PREREQUISITES.md`](docs/PREREQUISITES.md) | What the engine has to be doing first, then install, publish, pair |
| [`docs/INSTALL.md`](docs/INSTALL.md) | What the installer writes, every flag, uninstall, when the first install fails |
| [`docs/DUNED.md`](docs/DUNED.md) | The host service: its contract, its routes, its tests |
| [`docs/APPS.md`](docs/APPS.md) | Installing the iOS and macOS builds, first run, avatars, the eight bot states, re-signing |
| [`docs/PETS.md`](docs/PETS.md) | Desktop pets: the per-bot switch, the balloon, the badge, and what to check when one is missing |
| [`docs/DESKTOP-PETS.md`](docs/DESKTOP-PETS.md) | The design the pets were built from: window behaviour, decisions, risks |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | The protocol, the components, the state on disk |
| [`docs/RUST-FIRST.md`](docs/RUST-FIRST.md) | The rule that keeps the container Rust, the inventory of what is not, and the order it gets ported |
| [`docs/TROUBLESHOOTING.md`](docs/TROUBLESHOOTING.md) | Common failures and what each one means |
| [`docs/SECURITY.md`](docs/SECURITY.md) | Threat model, device model, what `duned` will not do |
| [`docs/CREDENTIALS.md`](docs/CREDENTIALS.md) | Login cards: a secret reaches the page without the bot ever seeing it |
| [`docs/INTEGRATIONS.md`](docs/INTEGRATIONS.md) | Eight services through your own Composio key, several named accounts each |
| [`docs/IMPORT-FROM-ANOTHER-PLATFORM.md`](docs/IMPORT-FROM-ANOTHER-PLATFORM.md) | Bringing bots in from another platform |
| [`docs/UI-PITFALLS.md`](docs/UI-PITFALLS.md) | UI rules to follow if you are changing the app |
| [`docs/QA.md`](docs/QA.md) | What is verified, by which test, and what only a build on a device can prove |
| [`docs/FOR-AGENTS.md`](docs/FOR-AGENTS.md) | The install as a runbook an agent can execute, end to end |
| [`llms.txt`](llms.txt) | The repo in the flat, machine-readable index format |
| [`setup/SKILL.md`](setup/SKILL.md) | The same install packaged as an agent skill |

## Development

Everything builds on GitHub-hosted runners — macOS for the apps, Ubuntu (`amd64` and native `arm64`)
for the host service and the container images — so no local Xcode is required to validate a change, and
a build never competes with the machine that is serving your bots.

```bash
# Swift packages (protocol, design system, renderer, cards, app state)
swift build && swift test

# Host service (Rust)
cd duned && cargo test && cargo build --release

# Generate the Xcode projects (they are never committed)
brew install xcodegen && xcodegen generate

# Build an app the way CI does
xcodebuild -skipPackagePluginValidation -project DuneApps.xcodeproj -scheme DuneMac -configuration Release
```

`-skipPackagePluginValidation` is not optional. The `a2ui` package — which `DuneA2UI` builds on —
ships an SPM build-tool plugin, and without the flag xcodebuild stops to ask whether to trust it
before it compiles anything. A CI run has nobody to answer, so it fails there instead.

The modules are `DuneKit` (protocol and transport), `DuneAppKit` (app state), `DuneVoice`,
`DuneRender`, `DuneCards`, `DuneConversation`, `DuneAttachment`, `DuneA2UI` and `DuneUI` (the design
system and the mark); the apps are `DuneMac` and `DuneMobile` against the `DuneApps` package.

### Versions

Two numbers, moving for different reasons:

- **The apps** are `0.1.<run>` — the marketing version defaults to the CI run number, a dispatch may
  name one, and a release tag is `v0.1.N`.
- **`duned`** has its own `version` in `duned/Cargo.toml`, released as tag `duned-vX.Y.Z`. It
  moves only when `duned/src/` or its bundled skills change. A client release does **not** bump it:
  a host-service number dragged along by app builds says nothing about the service. The CI job that
  builds `duned` runs `Tools/check_duned_version_bump.py` and refuses a source change that leaves
  the version alone.

CI runs the packages, both apps, the unsigned `.ipa`, the host service's Rust tests and the source
guards on every push. A `duned-v*` tag additionally publishes the `duned` binaries and both container
images — `slim` and `full`, for `amd64` and `arm64` — built natively on GitHub's runners and pushed to
`ghcr.io/macblizzard/dunebot`. The repository is public, so those minutes are free; the app builds stay
on a Mac (`Tools/release/build_on_mac.sh`) because they need Apple's SDK and your own signing. See [`CONTRIBUTING.md`](CONTRIBUTING.md) for the jobs and [`docs/QA.md`](docs/QA.md)
for what each one can and cannot prove.

## Status

Working and in daily use on iOS and macOS. The apps are unsigned: the iOS build is installed through
AltStore/SideStore with your own signing certificate, and the macOS build opens with a right-click →
Open the first time. Notarization and TestFlight are deliberately out of scope until there is an
Apple developer account behind them — the honest cost is documented in [`docs/APPS.md`](docs/APPS.md).

## License

MIT — see [`LICENSE`](LICENSE).
