# Rust-first

The backend is Rust. This page is the rule that says so, the reasons it is worth the occasional
annoyance, the list of what already breaks it, and the order in which that list gets shorter.

It is enforced, not aspirational: `Tests/test_rust_first.py` fails when a runtime file outside
`duned/` is Python, Node or Go, when the rule statement below is edited away, when the inventory
loses a row, and when a row loses its verdict.

## The rule

> **No interpreter runs inside the Dunebot container.** Every program the product ships and executes
> at runtime is compiled Rust — one binary, no runtime to install beside it. The only permitted
> exceptions are the two in [What may break the rule](#what-may-break-the-rule): harness binaries
> somebody else builds, and tooling that never leaves a build, test or release machine.

"Runtime" means the container: what `setup/install.sh` puts on a host, what `duned` executes, and
anything an agent under `duned` is told to execute. It does **not** mean the app (Swift), the test
suite, or `Tools/`. Those are outside the container and this page says nothing about them.

The operational definition, if you want to check by hand rather than by reading this page:

```sh
git ls-files '*.py' '*.js' '*.mjs' '*.go' '*.java' '*.kt' \
  | grep -v -e '^Tests/' -e '^Tools/' -e '^docs/' -e '^fixtures/' -e '^\.github/'
```

Every hit is either a row in [the inventory](#inventory), or a bug in this page.

## Why

**Image size.** `duned` is one 4.3 MB binary and needs nothing on the host. The service it replaced
was a virtualenv with 117 packages. For scale: on the machine this was written on, the CPython
interpreter alone is 8 MB and its standard library another 55 MB — an order of magnitude more than
the whole daemon, before a single package is installed. A container that carries an interpreter
carries it in every layer, forever, for every bot.

**Cold start.** The daemon is started by an init system, restarted on upgrade, and started again by
every operator who runs it by hand. A binary maps and runs. An interpreter resolves imports, builds
bytecode caches and allocates a heap before the first line of program code executes; on a small
host that is most of the time before the port opens.

**One toolchain.** `cargo build --release --locked` is the whole build. A second language means a
second lockfile, a second dependency audit (`cargo audit` and `osv-scanner` see one graph today), a
second set of pinning rules, and two answers to "what is in this image?".

**No interpreter in the container.** This is the one that bites in practice, and it is not
theoretical — see [what already violates it](#what-already-violates-the-rule-today). An interpreter
in the image means an interpreter is reachable from a tool call, means a script that a model can be
talked into writing is *executable*, and means a package manager exists in a container that is
supposed to hold one file and one SQLite database. Nothing in `duned` shells out to an interpreter
outside `#[cfg(test)]`, and that property is worth keeping: it is why `Command::new("python3")` is a
review failure and not a style note.

**Cross-arch builds.** Four targets are published from one matrix — `linux-x86_64`, `linux-aarch64`,
`darwin-arm64`, `darwin-x86_64` — by adding a `rustup target` and a cross linker. A Python runtime
would need a per-arch base image, or a wheel set, or a `--platform` story for every third-party
dependency; Rust needs `cargo build` with one extra flag. The installer's asset names
(`duned-linux-aarch64` …) are the contract, and they stay a copy of one file per arch.

## What may break the rule

Exactly two things. Everything else is a `PORT_TO_RUST` item, including "it is only 200 lines",
"the base image has Python anyway", "the tests need it so the image might as well", and "it is
temporary".

### 1. Third-party harness binaries we do not build

`duned harness run` spawns a coding-agent CLI and speaks ACP to it. Those CLIs are other people's
products — `opencode` and `omp` (Oh My Pi) are both TypeScript programs — and we supervise them, so
their runtime is their business. The gateway cannot make them Rust, and pretending otherwise would
mean not supporting harnesses at all.

**What "a harness binary" is allowed to be.** Both are shipped as **one compiled executable** with
their runtime *embedded*: `opencode`'s musl single binary and `omp`'s bun-compiled standalone. The
slim image has no interpreter at all. The full image adds Node — and the npm that travels with it —
because `codex` and `dsh` are npm packages, and a package has to be updatable from Settings without
a new image; it also adds `python3` for the bot's own scripts. None of that is a compiler, and
`Tests/test_container_assets.py` checks that the runtime stage installs no build tool. Their one
shared runtime dependency is a C++ library, `libstdc++`, which is in the inventory below because it
is a non-Rust runtime dependency even though it is not an interpreter.

This matters because the npm package for `omp` **cannot** be used, and was measured rather than
assumed: its native addon (`@oh-my-pi/pi-natives-linux-x64`) is glibc-only with no musl build, so on
an alpine base `bun` refuses to load it (*"glibc-targeted native addons cannot be loaded on
Alpine/musl even with gcompat"*). The exception is therefore used in its narrowest form: the pinned
**release binary**, checksum-verified at build time, run once during the build so a wrong download
fails there rather than at the first turn.

The constraints that keep this from becoming a loophole:

* A harness is **opt-in per bot**: a binding names one, and a container with none installed still
  boots, pairs and serves every route. `duned harness probe <driver>` is how an operator finds out
  what is missing, in one sentence.
* We do not **vendor or build** a harness. No Node or Rust toolchain in the image, no `bun`
  install, no Python in a harness's place, and no `node_modules` tree per bot. The two npm
  harnesses are installed once at build time as global packages, and npm is in the image only to
  let Settings update those packages. If the host has no `opencode`, `probe` says so.
* The ACP client, the driver table, the MCP host and the supervisor are ours and are Rust
  (`duned/src/harness/`). The exception covers the child process, not the glue.

### 2. Build-time-only tooling

`Tests/` (193 files), `Tools/` (18 Python + 3 Node), `scripts/` (5 shell + 1 Python),
`.github/workflows/` (3) and `setup/install.sh` run on a build, test, release or install machine.
They may be Python, shell or anything else, because they are never installed by
`setup/install.sh`, never named by a shipped skill, and never reachable from a route or a tool call.

Three rules keep "build-time only" true:

* If `setup/install.sh` installs it, it is not build-time. The installer's own dependency surface is
  shell, `curl`/`wget`, `sha256sum`/`shasum`, `tar`, `install`, `systemctl`/`launchctl` and
  `tailscale` — all read by `command -v`, all reported by name when absent.
* If a skill under `duned/assets/agent-skills/` names it, it is not build-time. Skills are product
  text; a command in one is a command a model will run.
* If a test would silently pass when the tool is absent, say so where the test lives (see
  [`duned/src/skills.rs`, which skips when `python3` is missing](#backlog)).

### Not exceptions, written down so nobody argues for them later

| Tempting | Why it is still refused |
|---|---|
| "The engine is Python, so the image needs Python anyway" | The engine is a **separate program** this repository supervises and does not own. It is the single largest hole in this policy and the reason the harness path exists — see below. It is not a licence to add a second one. |
| "Python's in the base image, so a script costs nothing" | A script costs an interpreter in the image, an execution path from a model, and a second thing to audit. If the base image has Python, that is a fact to remove, not to rely on. |
| "There is no crate for it" | Then vendor the algorithm, or the capability does not ship. `duned` already hand-rolls a QR matrix and embeds a PDF writer to avoid a dependency it did not want. |
| "It is a throwaway" | Throwaways get installed. `Tools/` is where throwaways live, and `Tools/` never ships. |
| "It only runs on the Mac" | The Mac runs `duned` too, from the same four-target matrix. |

## What already violates the rule today

Stated plainly, because a policy that opens with a clean sheet is a policy nobody trusts.

1. **The container needs `python3`.** At boot, `duned` writes five Python programs into
   `<state>/bin/` (`skills::install_scripts`, called from `main.rs` immediately after the state dir
   exists) and renders six bundled skills, four of which name those programs — one through
   `@@CLI@@`, three through `@@BIN@@`. The skills tell a model to run
   `python3 <state>/bin/dune_signin.py …`; the model does, because that is the instruction. A host
   without Python does not fail at install — it fails mid-task, inside a chat, with
   `python3: not found`.
2. **Two of those five also need the engine's Python package tree.** `dune_browser.py` and
   `dune_desktop.py` do not merely *call* Python: they set `PYTHONPATH` to the engine's install root
   and `import tools.bot_desktop` inside a child process, because browser resolution and Xvfb
   lifecycle live there. Those two scripts therefore depend on the engine being installed, not just
   on an interpreter being present — the strongest coupling in this list.
3. **The install ends by starting a Python process.** `setup/install.sh` finishes with
   `Start the engine this service relays to:` and prints the engine's own command. The engine is the
   agent loop, it is Python, and `duned` refuses to double-run a gateway for the same home
   (`gateway_guard.rs` recognises three spellings of it, one of them
   `<venv>/bin/python -I -m <module> gateway run`). Until the harness path replaces the engine for a
   given bot, the container is Rust + Python + a harness.
4. **The tests that prove the scripts still work can silently skip.** `duned/src/skills.rs` runs the
   bundled scripts under `python3` and prints `skipping: python3 is not on PATH on this build host`
   when it cannot. On a Rust-only CI image those tests stop testing anything and the suite stays
   green — which is exactly how a broken asset ships.
5. **`duned` shells out to `tar`, `hostname` and (on the container display backend) `docker`.** Not
   interpreters, so not the rule — but they are non-Rust runtime dependencies, so they are in the
   inventory with verdicts.

Everything else in the container is already Rust, and it is worth saying what that looks like:
pairing, devices, tickets, the WS relay, attachments, genui, cards, office documents, voice proxying,
push, previews, rooms, search, credentials, integrations, local computers, the browser channel, the
display routes and the whole harness gateway are `duned/src/*.rs`.

## How to add a capability

The default is a Rust module in `duned`. Read the shape off the caller, not off the old scripts:

| The caller is | Give it | Where |
|---|---|---|
| an app (iOS/macOS) | an HTTP route | `duned/src/<name>.rs` + a `.route(...)` in `main.rs` |
| a harness agent (ACP) | an MCP tool on the loopback server | `tool_specs()` + `call_tool()` in `harness/mcp_host.rs` |
| an operator, or a skill that runs a command | a `duned` subcommand | `cli.rs` + a module function |
| another host process | none — it is already Rust | — |

**1. Name the capability by what it does, not by the script it replaces.** `bot_browser` and
`screen_observe` are capabilities; `dune_browser` is a filename.

**2. Put the decision in a pure function and the I/O beside it.** Every module in `duned/src/` does
this, which is why the behaviour is pinned by `#[test]` functions in the same file as the decision:
`gateway_guard::decide`, `mcp_host`'s path confinement and `credentials`' card state machine are all
testable without a socket, a browser or a Mac.

**3. Expose it to the harness as an MCP tool when an agent needs it.** Five tools exist today —
`host_time`, `fs_list`, `fs_read`, `shell_exec`, `bot_state` — and the pattern for a sixth is a
schema and a match arm:

```rust
// harness/mcp_host.rs — tool_specs()
json!({
    "name": "screen_observe",
    "description": "One JPEG of the bot's own screen. Paths are relative to the workspace.",
    "inputSchema": {
        "type": "object",
        "properties": {"save": {"type": "string", "description": "Where to write the JPEG"}},
        "additionalProperties": false
    }
}),

// harness/mcp_host.rs — call_tool()
"screen_observe" => observe_tool(grant, arguments).await,

#[test]
fn screen_observe_is_advertised_with_its_schema() {
    let spec = tool_specs().into_iter().find(|t| t["name"] == "screen_observe").unwrap();
    assert_eq!(spec["inputSchema"]["properties"]["save"]["type"], "string");
}
```

Keep the rules the existing tools keep: the token decides who the caller is (never a request
field), file paths are confined to the turn's workspace, argv is an array and never a command
string, output is capped, and a failure is an `isError: true` *result* with a sentence a model can
act on — not a protocol error.

**4. Never write a new script.** If a skill has to name a command, use the placeholders the renderer
already substitutes (`@@API@@`, `@@BROWSER@@`, `@@TOKEN_FILE@@`) and a `duned` subcommand. The
`@@BIN@@` placeholder is the directory the scripts land in; after the port it holds one `duned`
symlink and the skill line reads `@@BIN@@/duned tool browser open`. No `.py`, no shebang, no
`python3` in a skill.

**5. Test the thing that would break.** A pure decision gets a unit test next to it. A route gets an
integration test in `duned/tests/` or the Python suite (`Tests/`) when what must be proven is the
shipped text. A tool gets a `tool_specs()` assertion plus a call through `call_tool`.

**6. Do not add the escape hatch.** No `sh -c`, no interpreter, no `Command::new("python3")` outside
`#[cfg(test)]`. If a dependency is genuinely C, say so in the `Cargo.toml` comment the way `rusqlite`
and `flate2` do — a pinned, audited crate with `rust_backend` is not the same thing as an
interpreter.

## Inventory

Every non-Rust thing on the product's runtime path today, with a verdict. `—` means out of tree:
the repository does not contain it, so the staleness check cannot see it and a human has to.

Verdicts:

* **PORT_TO_RUST** — it runs in the container today and must become Rust.
* **KEEP_RUNTIME** — it runs at runtime and legitimately is not Rust, with the reason given.
* **KEEP_BUILD_ONLY** — not on the container's runtime path: build, test, release, or a one-shot install.
* **DELETE** — it should stop existing rather than be ported.

| Path | What it is | Runs in | Verdict | Why |
|---|---|---|---|---|
| `duned/assets/agent-skills/bin/local_computer.py` | 421-line stdlib HTTP client for the local-computer routes: `execute`, `observe`, `act`, `browser`, `files`, `ask`, `resume` | container, run by an agent | PORT_TO_RUST | Seven entry points over `/v1/local-computers/*`, which are already Rust; the port is mechanical (`duned tool computer`) |
| `duned/assets/agent-skills/bin/dune_signin.py` | 945-line stdlib client: card lifecycle, page fill, OTP, vault store/use | container, run by an agent | PORT_TO_RUST | Largest of the five. `/v1/credentials/cards/*` and `/v1/browser/act` already exist; the work is the fill/verify state machine and keeping "no verb prints a secret" |
| `duned/assets/agent-skills/bin/dune_browser.py` | 297-line client that launches the bot browser | container, run by an agent | PORT_TO_RUST | The one port that needs a *new* Rust module: browser resolution, profile dir, `systemd-run` detach. Today it imports the engine's `tools.bot_desktop` |
| `duned/assets/agent-skills/bin/dune_desktop.py` | 71-line client that starts/stops the bot desktop | container, run by an agent | PORT_TO_RUST | Small, but it imports the engine's `tools.bot_desktop.runtime`; `/v1/display/start`, `/stop` and `/status` already exist, so the port should call its own routes instead |
| `duned/assets/agent-skills/bin/dune_integrations.py` | 230-line stdlib client for the integrations routes | container, run by an agent | PORT_TO_RUST | Pure client of four existing Rust routes; the cheapest of the five (`duned tool integrations`) |
| `duned/src/bot_admin.rs` | shells out to `tar -czf` to archive a deleted bot | container | PORT_TO_RUST | The only use of an external archive binary; the `tar` crate writes the same gzipped archive with no PATH dependency |
| `duned/src/backup.rs` | shells out to `hostname` to name an export | container | PORT_TO_RUST | `libc::gethostname` is already linked (`libc` is a dependency); a shell-out for one string is how `PATH` becomes a runtime requirement |
| `duned/assets/genui/app.mjs` | 223 KB bundled React shell served to `/v1/genui/host` | the app's `WKWebView` | KEEP_RUNTIME | Embedded in the binary with `include_bytes!` and executed by the client's JavaScript engine, which every app already has. There is no interpreter in the container |
| `duned/assets/genui/jsx.mjs` | the JSX runtime the shell imports | the app's `WKWebView` | KEEP_RUNTIME | Same client-side bundle; nothing executes it on the host |
| `duned/assets/genui/sdk.mjs` | the plugin SDK slice the shell re-exports | the app's `WKWebView` | KEEP_RUNTIME | Same. It re-exports the engine plugin SDK's surface, which the plugin bundle imports by specifier |
| `duned/assets/genui/host.html` | the board host page, with the import map | the app's `WKWebView` | KEEP_RUNTIME | It is a page. Serving Rust instead of HTML is not a thing |
| `duned/assets/web/blocks.js` | the block-card renderer: every type in `docs/BLOCKS.md`, the formula grammar, and the interactions — served from the binary at `GET /app/assets/blocks.js` | the reader's browser, from the `/app` page | KEEP_RUNTIME | A page is drawn by the browser that has one; nothing on the host executes it, exactly as with the genui shell. It lives in `duned/assets/` rather than in a Rust string because it is the file a new block type is added to, and `include_str!` still embeds it in the binary |
| `setup/plugins/dune-genui/desktop/plugin.js` | the card plugin, installed into the engine home and read live | the app's `WKWebView` | KEEP_RUNTIME | Deliberately live so a plugin update needs no app rebuild; it is imported by the shell, never run by `duned` |
| `browser-extension/background.js` | the sign-in extension that dials `/v1/browser/ws` | the bot's Chromium | KEEP_RUNTIME | Its other end is a browser; the JS is the client of a Rust route, and the browser is the thing being driven |
| `browser-extension/popup.js` | the extension's popup UI | the bot's Chromium | KEEP_RUNTIME | Same |
| `Apps/DuneMac/Resources/novnc/` | 54 vendored noVNC files (the bot-computer viewer) | the app's `WKWebView` | KEEP_RUNTIME | Third-party vendor code shipped inside the app bundle, not the container. Replacing it would mean rewriting a VNC client for no gain |
| `Apps/DuneMobile/Resources/novnc/` | the same 54 files for iOS | the app's `WKWebView` | KEEP_RUNTIME | Same |
| — | the agent engine: bots, sessions, transcripts, 47 tools | host, beside `duned` | KEEP_RUNTIME | Supervised, not owned. It is the hole in this policy and the reason the harness path exists; it is not one this repository can close by porting a file |
| — | harness binaries (`opencode`, `omp`) | host, spawned per turn | KEEP_RUNTIME | Third-party ACP agents we do not build; opt-in per bot, never required to boot. In the full image each is **one checksum-pinned release binary** with its runtime embedded (opencode: Node; omp: bun) — a harness is never a `node_modules` tree on the image. (The full image carries Node and npm for `codex`/`dsh`, which are npm packages installed globally at build time; npm is also how those two update.) |
| — | `libstdc++` (both harness binaries link it) | full image only | KEEP_RUNTIME | The one shared object either binary needs, and a C++ runtime rather than an interpreter: it is the reason the full image is not distroless, and it is absent from the slim image |
| `duned/src/display_host.rs` | spawns `Xvfb`, `x11vnc` and a window manager per bot | host, one process tree per screen | KEEP_RUNTIME | The display *is* those two programs: there is no X server to link against without them, and writing one is not on the table. Frames and input do not shell out — `rfb.rs` reads a framebuffer and writes `PointerEvent`/`KeyEvent` over loopback, so no screenshot binary and no X client are in the image |
| `duned/src/display_container.rs` | shells out to the `docker` CLI | container display backend only | KEEP_RUNTIME | Docker *is* the runtime being asked for; a Rust daemon API client would still need the daemon. Only reached when `DUNE_DISPLAY_BACKEND=container` |
| `Tests/` | the Python suite, 193 files | build/test host | KEEP_BUILD_ONLY | Never installed by `setup/install.sh`, never named by a skill, never reachable from a route |
| `Tools/` | 18 Python + 3 Node helpers: release, CI, docs site, fixtures | build/release host, operator's machine | KEEP_BUILD_ONLY | Signing, publishing, icon rendering, doc building. They talk to GitHub and Xcode, not to a running product |
| `scripts/smoke-relay.py` | end-to-end relay smoke test | operator's machine, by hand | KEEP_BUILD_ONLY | Needs the third-party `websockets` package and a live engine; it is a QA tool, and `docs/QA.md` is where it belongs |
| `duned/tests/fixtures/fake_acp.pl` | a fake ACP agent the gateway tests spawn | build/test host | KEEP_BUILD_ONLY | It is the thing under test in `duned/tests/harness.rs`; a Rust fixture would be a second ACP implementation |
| `setup/install.sh` | 942-line POSIX shell installer | install time, once | KEEP_BUILD_ONLY | Not in the container's steady state. Verified: it invokes no interpreter — only `curl`/`wget`, `sha256sum`, `tar`, `install`, `systemctl`/`launchctl`, `tailscale` |
| `.github/workflows/` | 3 workflows (CI, release matrix, store sync) | GitHub runners | KEEP_BUILD_ONLY | Build and publish only |
| `Tools/local_computer.py` | a second copy of the bundled computer CLI | operator's machine | DELETE | Byte-identical to the bundled copy and pinned that way by a test; after the port there is one implementation and no copy to keep in sync |
| `Tests/test_bundled_cli_matches_repo_copy.py` | the test whose only subject is that duplication | build/test host | DELETE | It exists to stop two copies drifting. Delete it in the same commit as the copy |

Counts: **7 PORT_TO_RUST · 15 KEEP_RUNTIME · 6 KEEP_BUILD_ONLY · 2 DELETE** (30 rows).

## Migration backlog

Ordered in three groups: the five ports that remove the interpreter (cheapest first), the two tools
that make them usable without a shell, then the clean-up and the work that lets the engine go.
Effort is a working-day estimate for one person who knows the code: S ≤ 2 h, M ≤ 1 d, L ≤ 3 d,
XL > 3 d.

| # | Item | Scope (one line) | A harness reaches it through MCP today? | Effort |
|---|---|---|---|---|
| 1 | `duned tool integrations` | Port `dune_integrations.py` to one subcommand over the four existing `/v1/integrations` routes | No — needs a new tool (`integrations_run`) or a `shell_exec` to the subcommand | M |
| 2 | `duned tool computer` | Port `local_computer.py` to one subcommand with `execute`, `observe`, `act`, `browser`, `files`, `ask`, `resume` | **Partly** — `shell_exec` covers execute; `observe` (screenshot) is not reachable at all | L |
| 3 | `duned tool desktop` | Port `dune_desktop.py` to start/stop/status over its own `/v1/display/*` routes, removing the engine import | No — new tool (`screen_start`) | S |
| 4 | `bot_browser` module | New Rust module: resolve the browser, the profile dir, launch detached (`systemd-run`, `Popen` fallback), wait for the extension to connect; then `duned tool browser open` and `duned tool browser status` | No — new tool (`browser_open`) | L |
| 5 | `duned tool signin` | Port `dune_signin.py`: card lifecycle, fill into the live page, OTP, vault store/use, `login` orchestration | No — new tool (`ask_owner`), because a card is an app surface, not a shell command | XL |
| 6 | `screen_observe` MCP tool | One JPEG of the bot's own screen as a tool result, so computer-use stops being a script | No — new tool; this is the computer-use gap | M |
| 7 | `fs_write` MCP tool | Write one text file inside the workspace; today a harness can read but not write | No — new tool; the file gap | S |
| 8 | Delete the scripts | `BUNDLED_SCRIPTS`, `install_scripts`, the `@@BIN@@` renderer branch, `Tools/local_computer.py` and its duplication test, and the four skill bodies that name a script | — | S |
| 9 | Replace the `python3` tests | `duned/src/skills.rs`'s script tests become `duned`-CLI tests, so nothing skips when there is no interpreter | — | S |
| 10 | Push without the engine | `push.rs` watches each bot's engine `state.db`; a harness turn writes no such row, so a harness bot gets no banner. Needs a turn-complete hook the gateway can call | **Yes** for delivery (`/v1/push/*` is Rust), no for the trigger | M |
| 11 | Voice for a harness | `/v1/voice/transcribe` and `/v1/voice/synthesize` are Rust; the *agent-side* STT/TTS tool is the engine's. Add `transcribe`/`speak` MCP tools over the existing routes | No — new tools | M |
| 12 | `tar` crate | Replace the `tar -czf` shell-out in `bot_admin.rs` | — | S |
| 13 | `libc::gethostname` | Replace the `hostname` shell-out in `backup.rs` | — | S |
| 14 | Harness default | Make a harness binding the default for new bots so the engine becomes optional, and the container can ship without an interpreter | — | XL |

Items 1–5 are the interpreter. Items 6–7 are what makes 1–5 usable *without* a shell, which is the
point: a harness that can only reach the host through `shell_exec` has the scripts' shape with none
of their error messages. Item 14 is the only one that lets the container drop Python entirely, and it
is the reason 10 and 11 are on the list at all.

## Enforcement

`Tests/test_rust_first.py`, four checks plus two that keep this page honest:

1. **No Python, Node or Go on the runtime path.** Every tracked `.py`/`.js`/`.mjs`/`.cjs`/`.ts`/
   `.go`/`.java`/`.kt` outside `duned/`, `Tests/`, `Tools/`, `docs/`, `fixtures/` and `.github/` must
   be on an allowlist. The allowlist is one line per entry with its reason, and each entry is
   resolved: an entry that matches nothing fails, so the list cannot rot into fiction.
2. **The rule statement survives.** The doc must still carry the rule as one quotable sentence. A
   policy whose rule can be edited into a suggestion is not a policy.
3. **The inventory survives.** The table must exist, with its five columns.
4. **Every row has a verdict.** A row with an empty or unknown verdict fails, and every row that
   names a repository path must resolve to a file or directory that exists.
5. **Every non-Rust file inside `duned/` is in the inventory.** A new helper added to
   `duned/assets/` fails the suite until it is documented and given a verdict — which is the only
   way an inventory stays true.
6. **The counts in this page match the table.** The `Counts:` line is parsed and compared, so adding
   a row without updating the total fails.

What it cannot see, and where a reviewer has to look:

* Anything outside the repository — the engine, the harness binaries, a Python in the base image.
* Whether an allowlisted file is *still* build-time only. The entry says why it was; if
  `setup/install.sh` starts installing it, the test does not know.
* Code hidden in a string (`include_bytes!` of a script) or fetched at runtime.

The last two are why the inventory has a "Runs in" column rather than a bare verdict: the reviewer's
question is "where does this execute?", and the answer is the argument.
