# DuneBot

**A free, open-source, self-hosted alternative to Grok bots.**

Run AI agents on your own host and work with them from the browser, macOS, or iOS. Choose a harness for each bot, bring your own model provider, and use the same workspace to chat, work with files, run routines, and review requests that need your input.

**Website: [dunebot.app](https://dunebot.app)** · **Documentation: [dunebot.app/docs](https://dunebot.app/docs/)**

[Get started](#get-started) · [Harnesses](#agent-harnesses) · [Documentation](https://dunebot.app/docs/) · [Releases](https://github.com/macblizzard/dunebot-releases/releases)

**Current releases (2 Jan 2027):** the web app ships with host service `duned 0.11.74` — the image keeps `pywinrm` installed by default and the release adds reliable Bark completion notifications (readable Markdown-stripped reply previews, delivery-confirmed watermarks and per-device retries). The current iOS app is `0.1.874` (build `874`) — fixes approval-card loading and retries, sizes approval/task cards to their full rendered content so buttons stay visible, and restores known relay senders’ names and avatars. It includes the consolidated iOS protections preserving drafts, attachments and reply selections across delayed or failed sends, serializing queue recovery, correcting Atlas reply attribution, and retaining completion Live Activities and readable notification previews. It keeps the native frosted header, unread back pill and full tool-call modal. The current macOS app remains `0.1.848` (build `848`) from the previous cut. [Host and web release](https://github.com/macblizzard/dunebot-releases/releases/tag/duned-v0.11.74) · [iOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.874) · [macOS app release](https://github.com/macblizzard/dunebot-releases/releases/tag/v0.1.848) · [All releases](https://github.com/macblizzard/dunebot-releases/releases)

![MIT licensed](https://img.shields.io/badge/license-MIT-blue) ![Apple client requirements](https://img.shields.io/badge/Apple%20clients-macOS%2014%2B%20%7C%20iOS%2017%2B-black)

![DuneBot on macOS with the bot list and an open conversation](docs/media/shots/mac-chat.webp)

## What you can do

| Capability | What DuneBot provides |
| --- | --- |
| **Run a fleet of bots** | Give bots their own instructions, skills, conversations, and workspaces. Pick a harness and configure its provider and model. |
| **Keep its own memory** | Each bot replays its own memory document every turn and can edit it mid-turn with a `memory` tool. The Memory pane saves the same document. |
| **Work across devices** | Open the built-in web app or connect the native macOS and iOS apps. Follow streaming responses and tool activity, inspect complete tool-call commands and outputs from the phone, and see unread activity in its back control. Native clients also offer bot rooms, message reactions, Find in a conversation, quoting, and Share chat export as Markdown, HTML or JSON. |
| **Work with files** | Send images, PDFs, Word documents, and Excel spreadsheets, including while a turn is running. A harness that negotiates image input receives an `image_blocks` content block; otherwise the host sends a `text_fallback` notice naming the host path, and the bot can still read the file through its tools. Open files the bot returns from the conversation. In the Library, read Markdown as formatted text and preview PDFs without leaving the app. |
| **Review actions and answer questions** | Respond to permission requests and owner questions, or send a correction, while a turn is running. A correction can carry the same pictures and files as a first message. Supported clients render interactive cards for approvals, task progress, and email drafts; a card choice acts silently as the bot's next instruction, with its resolved tick remembered across reloads. |
| **Give a bot a computer** | Run a desktop and Chromium on a host with the required packages, or grant access to a paired Mac for computer use. The bot's Chromium loads the sign-in extension, so a login from a credential card is typed into the page and the bot is told only that it worked. |
| **Schedule recurring work** | Configure routines for repeat tasks and manage bot notes and instructions. The Jobs hub groups every bot's schedules, run history and errors in one place. |
| **See the host at a glance** | The More hub collects Jobs, token usage and cost, host Status, shared Tasks, workspace Artifacts and Settings in one searchable grid on both apps. |
| **Connect external services** | Connect Gmail, Google Calendar, Drive, Docs, Sheets, Maps, Cloudflare, and Vercel through your own Composio configuration. |
| **Use native device features** | Dictate prompts and play replies with host speech services, follow a turn in an iPhone Live Activity, share text or links into Dunebot from another iPhone app, or keep a bot on your Mac desktop as an animated pet. |
| **Move bots between hosts** | Export and restore bot configuration and content, or use the import workflow to bring bots from another platform. |

DuneBot itself is free under the MIT license. Model inference and connected services follow the terms and pricing of the providers you configure.

## Agent harnesses

`duned` runs agent CLIs through the Agent Client Protocol (ACP). It streams turn updates to the client and supplies host tools over the Model Context Protocol (MCP). Each bot has its own harness home and workspace.

| Harness | Runtime | Setup |
| --- | --- | --- |
| **OpenCode** | `opencode acp` | Included in the full Docker image. Configure a provider and model. |
| **Oh My Pi** | `omp acp` | Install the CLI and configure a provider or the CLI's credential store. |
| **OpenAI Codex** | `codex-acp` | Install Codex and its ACP adapter. Sign in with ChatGPT or configure an API key. |
| **DeepSeek Harness** | `dsh --profile acp` | Install the CLI and configure its provider credentials. |

Harnesses differ in authentication, model selection, image input, and session behavior. See the [harness guide](docs/HARNESS.md) and the [host prerequisites](docs/PREREQUISITES.md).

## Get started

### 1. Run the host

The one command is also the upgrade path. It installs a single container and keeps every bot, session and credential in a named volume.

```bash
curl -fsSL https://dunebot.app/install | sh
```

It prints the URL to open once `/v1/health` answers.

Prefer a checkout and Compose? Start the daemon on the Docker host and keep state in the Compose volume:

```bash
git clone https://github.com/macblizzard/dunebot.git
cd dunebot/deploy/docker
docker compose up -d
docker compose ps
```

The Compose configuration uses the image that bundles the harnesses: OpenCode, Oh My Pi, Codex through its ACP adapter, and DeepSeek Harness. Configure a provider and select a harness for your bot. The Docker guide covers persistent state and private remote access. [Docker deployment](deploy/docker/README.md)

For a native Linux or macOS deployment, follow the installer guide. [Native installation](docs/INSTALL.md)

### 2. Create the first account

Open [the local setup page](http://127.0.0.1:8788/setup) from a browser on the Docker host. Create the owner account and continue to `/app`. On a headless host, use the account CLI. [Account setup](docs/ACCOUNTS.md)

```bash
docker compose exec -it duned duned user add owner
```

### 3. Connect your clients

| Client | How to connect |
| --- | --- |
| **Browser** | Open `/app` on your DuneBot host. With the default local Compose setup, use `http://127.0.0.1:8788/app`. |
| **macOS 14+** | Download the disk image and sign in to your host. See the app guide for first-launch steps. |
| **iOS 17+** | Sideload the IPA using your own signing credentials. The app release includes an IPA and an AltStore source asset. |

For a phone or another computer, follow the Docker or native installation guide to make the host reachable. Both guides cover Tailscale for private remote access. The Apple builds are distributed unsigned. [Downloads](https://github.com/macblizzard/dunebot/releases/latest) · [Apple app setup](docs/APPS.md)

## Architecture and data

```text
Web browser / macOS / iOS
          |
          v
   duned (Rust host service)
      |
      v
ACP harnesses (opencode · omp · codex · dsh)
```

The host handles accounts, sessions, bot state, file transfers, and requests for owner input. It serves the web app and the API used by the native clients. Sign-in sessions can be revoked individually. Configured model providers and integrations may receive the data needed to perform a request. [Architecture](docs/ARCHITECTURE.md) · [Security and vulnerability reporting](SECURITY.md)

## Documentation

| Task | Guide |
| --- | --- |
| Deploy and manage the host | [Docker](deploy/docker/README.md) · [Native install](docs/INSTALL.md) · [Troubleshooting](docs/TROUBLESHOOTING.md) |
| Configure agents | [Harnesses and providers](docs/HARNESS.md) · [Import bots](docs/IMPORT-FROM-ANOTHER-PLATFORM.md) |
| Use the clients | [Web app](docs/WEB-APP.md) · [iOS and macOS](docs/APPS.md) · [Desktop pets](docs/PETS.md) |
| Set up computer use | [Bot-hosted desktop](docs/BOT-COMPUTER.md) · [Paired Mac](docs/LOCAL_COMPUTER.md) |
| Connect tools and manage credentials | [Integrations](docs/INTEGRATIONS.md) · [Credential cards](docs/CREDENTIALS.md) |
| Work with the brand | [Brand guide](docs/brand/brand.md) · [Brand assets](docs/BRAND.md) |
| Develop or automate installation | [Host service reference](docs/DUNED.md) · [Agent setup runbook](docs/FOR-AGENTS.md) · [QA](docs/QA.md) |

## Contributing

DuneBot includes a Rust host service in `duned/`, shared Swift packages in `Sources/`, and native apps in `Apps/`. The host and Apple clients have separate release versions.

```bash
cargo test --manifest-path duned/Cargo.toml
# On macOS, from the repository root
swift test
```

See the contributing guide for Xcode project generation, Apple build requirements, and CI. Report bugs on GitHub and use the security policy for private vulnerability reports. [Contributing](CONTRIBUTING.md) · [Issues](https://github.com/macblizzard/dunebot/issues) · [Changelog](CHANGELOG.md)

## License

DuneBot is licensed under the [MIT License](LICENSE). See [third-party notices](THIRD-PARTY-NOTICES.md) for bundled components and attribution.
