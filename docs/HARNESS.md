# The harness gateway

`duned` hosts a coding-agent CLI directly: it spawns it as a supervised child, speaks **ACP v1** to it
over stdio, and gives it the host's own tools over a **loopback MCP server**. This is how every bot
runs — a bot is a binding plus a harness home, every turn is an ACP session, and the transcript is
this daemon's own store. There is no second transport beside it.

## What runs, in order

```
duned harness run BOTID --prompt "…"
  │
  ├─ binding::load      $DUNE_HOME/bots/BOTID/harness/binding.json → harness id, model, persona
  │                     home  = $DUNE_HOME/bots/BOTID/harness   (this bot's login lives here)
  │                     workspace = <home>/workspace            (the only place fs_* may read)
  │
  ├─ mcp_host::start    bind 127.0.0.1:0, ephemeral port
  │
  ├─ AcpClient::spawn   `opencode acp`, env = HOME + XDG roots → the bot's home
  │
  ├─ initialize         protocolVersion 1 + clientCapabilities (no fs/terminal advertised)
  │
  ├─ turn token         minted here, after the child exists, immediately before it is handed over
  │
  ├─ session/new        cwd = workspace, mcpServers = [{type:"http", url, Authorization: Bearer …}]
  │
  ├─ session/prompt     one text block; the persona is prepended unless the agent advertised
  │                     sessionCapabilities.systemPrompt
  │
  ├─ session/update …   streamed out as JSON lines while the prompt is in flight
  │  session/request_permission … answered with the narrowest allow the agent offered
  │
  ├─ turn done          token revoked (drop), MCP listener closed
  └─ shutdown           SIGTERM, 5 s grace, SIGKILL
```

`duned harness probe <driver>` is the same path without a session: spawn, `initialize`, print the
negotiated capabilities, exit non-zero if that fails. Run it before trusting `run`.

## Output contract

`run` prints **one JSON object per line** on stdout. Diagnostics go to stderr.

| `type` | when | fields |
|---|---|---|
| `model_config` | the binding named a model the driver reads from a file | `path` |
| `initialized` | after ACP `initialize` | `driver`, `protocolVersion`, `agent{name,version}`, `capabilities{mcp.http,systemPrompt,loadSession}` |
| `binding` | after `initialize`, before the session | `bot`, `harness`, `model`, `config` (the binding file path), `fromDefault`, `workspace` |
| `session` | after the session exists (loaded or new) | `sessionId`, `bot`, `resumed` (`true` when `session/load` produced it), `contextChars` (only when transcript rows were injected into a fresh session), `instructionsChars` (only when the standing block travelled: a new session, a changed document, or the twelve-turn re-anchor — see `prompt_delivery`) |
| `attachments` | when the turn carries attachments, before the prompt is sent — or when a steer carries them, mid-turn | `route` (`image_blocks` or `text_fallback`), `reason` (the sentence the route decision made), `negotiatedImage`, `tableImages`, `items[{name,path,mime,bytes,outcome,reason}]`, `steer` (`true` only on a correction's own attachments; absent on the turn's first prompt) |
| `update` | every `session/update` | `sessionId`, `kind` (e.g. `agent_message_chunk`), `text` when it is the assistant's text, `thought` when it is `agent_thought_chunk`, `update` (the raw object) |
| `permission` | every `session/request_permission` | `sessionId`, `toolCallId`, `title`, `kind`, `decision` (option id, or `null` = cancelled), `decidedBy` (`default` when nobody is watching, `owner` when an `Approver` answered, `settings` when the host's saved Allow-always answered with an option the request itself advertised) |
| `server_request` | every owner question (`ask_owner`, and permissions when an owner is attached) | `jsonrpc`, `id` (`srq-…`), `method` (the card kind), `params` — the exact JSON-RPC request frame the apps answer |
| `request.cancel` | an owner request that expired or was withdrawn | `id`, `method`, `reason` — no payload |
| `cancel` | the caller's cancel switch was seen, once | `sessionId`, `reason` (`requested`) |
| `notification` | any other agent notification | `method`, `params` |
| `agent_closed` | the child's stdout closed | `reason` |
| `lagged` | an event subscriber fell behind | `skipped` |
| `turn_done` | the turn ended | `sessionId`, `stopReason`, `updates`, `permissionRequests` |
| `error` | the turn could not run | `code`, `message` — and a non-zero exit |

`stopReason` is the agent's own: `end_turn`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled`.

**Exit codes.** `0` when the turn (or the probe) succeeded; `1` when it did not — with the reason on
stderr and an `error` line on stdout; `2` for a usage error (a missing `--prompt`, an unknown flag),
which starts nothing. A turn that goes **silent** for `DUNE_HARNESS_TURN_TIMEOUT` seconds (600 by
default) sends `session/cancel`, reports `harness_stalled` with the sentence "no output for 600s; sent
`session/cancel`", and exits `1`; the child is then SIGTERM'd, given 5 s, and SIGKILL'd. A turn that
keeps producing updates is **never** cancelled for its length — only the whole-turn backstop
(`DUNE_HARNESS_TURN_CEILING`, six hours by default) ends it, and that one reports `turn_ceiling`.
The backstop is wall-clock time from the turn's start and nothing restarts it, so `wait`/job-widget
traffic cannot keep a turn alive past it; on expiry the normal cancel ladder runs (so the turn's
background jobs die with its process group) and the bot goes idle.

## Asking the owner

A harness turn can now **stop and ask the person behind the bot**. The tool is `ask_owner`; the
answer comes back through the `server_request` contract the apps render, so no parallel contract was
invented for the ask.

### The tool contract

```
ask_owner {
  kind:    "approval" | "clarify" | "sudo" | "secret" | "vault.code" | "terminal.read"
  prompt:  "the question, in one sentence"
  options: ["staging", "production"]        // optional; a choice, not free text
  detail:  "context the owner needs"        // optional
}
```

`kind` is exactly one of the server-request methods both apps already answer
(`duned/src/harness/owner.rs`, `Sources/DuneAppKit/AppModel.swift`). Anything else is refused with an
error that names the list — a seventh kind would be a card no app can draw.

**It blocks.** The tool call does not return until the owner answers or the wait expires. The
request crosses to the app as a JSON-RPC frame — id `srq-<12 hex>`,
`method` = the kind, `params` = `{prompt, command, detail?, choices?, allow_once, allow_permanent}`
(the field names the cards read, with the same array in both `choices` and `options`). `OwnerEvent::frame`
builds it once for every surface, so no two surfaces can drift. On the HTTP turn's event stream
(`GET /v1/bots/{bot}/events`, SSE) the `server_request` event carries exactly that frame:

```
event: server_request
data: {"jsonrpc":"2.0","id":"srq-9f2c1a4b77e0","method":"approval","params":{…}}
```

The app posts the answer to `POST /v1/bots/{bot}/messages/{turn_id}/answer` (device-authenticated,
the same credential as `…/cancel`) with the JSON-RPC response:

```
{"id": "srq-9f2c1a4b77e0", "result": {"choice": "once"}}
```

The body's `result` is the app's own answer shape — `{"choice": "once"|"always"|"deny"}` or
`{"answers": {field: value}}` — and is passed to the turn's owner hub untouched. `200` means the
waiting call has it; `409 request_not_waiting` means the card is stale (answered, withdrawn, or
never this turn's) — a stale card must never read as consent. The answer is routed back to the
waiting call by request id:

| owner said | the harness reads |
|---|---|
| `choice: once` / `always` (approval, clarify choice) | `{ok:true, kind, answer:{choice:…}}` |
| `choice: deny` | `{ok:false, kind, denied:true, answer:{choice:"deny"}}` — a **delivered answer**, not a transport failure |
| `answers: {…}` (clarify text, secret entry) | the same object under `answer` |
| nothing (timed out) | an `isError` result: `the owner did not answer within Ns; the request was withdrawn` |
| withdrawn | an `isError` result: `the request was withdrawn before an answer arrived` |

A timed-out request is withdrawn to the app as `{"type":"request.cancel","id":…,"method":…,
"reason":"timed out after Ns without an answer"}` — and
it is **logged without its payload** (a stderr line names the id, kind and timeout; the prompt is
not quoted). The turn stays resumable: the refusal is a tool result the model reads, the pending
entry is removed, and the turn token is untouched.

A **second** ask while one is pending is parked beside the first, not deadlocked and not refused:
both cards appear and either can be answered first. After `MAX_PENDING_ASKS` (8) unanswered asks the
tool fails immediately instead of queueing forever. The wait is `DUNE_HARNESS_ASK_TIMEOUT` seconds
(default 300, capped at 3600) — the same five-minute budget a clarify has always had, and the same
one the browser app uses, because it is read from `owner::ask_timeout()` in both places.

### Which surfaces can answer

| surface | can answer? | how |
|---|---|---|
| `POST /v1/bots/{bot}/messages` (HTTP turn route) | **yes** | the turn's `OwnerHub` is attached and its sink publishes `server_request` / `request.cancel` on `GET …/events`; the app posts `…/messages/{turn_id}/answer` |
| Browser app (`/app`) | **yes** | its turns use the same `OwnerHub`; a request becomes the form at `/app/bots/{bot}/approvals/{id}` — buttons for a choice, a masked text field when the card offers none (a `clarify` answer, a `secret`/`vault.code`/`sudo` entry) — and the post goes through `OwnerHub::answer` |
| `duned harness run` (CLI) | **no** | no owner is attached, so `ask_owner` is refused immediately with `no owner is attached to this turn`; permission requests keep the narrowest allow |

Both answering surfaces share one store, one id shape and one timeout: the only difference is how the
card is drawn. A caller that builds its own turn attaches a sink with `OwnerHub::attach(sink)` and
routes answers back with `OwnerHub::answer(id, result)`; `harness::OwnerApprover` is what bridges ACP
`session/request_permission` into the same hub when the caller supplies no other `Approver`.

### The secret rule

For `secret`, `vault.code` and `sudo` the owner's answer is **never returned to the harness as
text**. The result is:

```
{ok:true, kind:"secret", handle:"srq-…"}
```

The value is parsed and filed in the turn's grant table. `OwnerGrant`'s `Debug` redacts the values,
so even a log line that prints a grant cannot leak what the owner typed. The harness spends the
handle with the second new tool:

```
use_secret { handle: "srq-…", argv: ["sh", "-c", "kubectl apply …"] }   // argv: one command
```

* With `argv`, that one command runs (same caps and workspace confinement as `shell_exec`) with the
  value in its environment as `DUNE_OWNER_SECRET` — and **only** there. If the child prints the
  value back, `use_secret` redacts it from the returned `stdout`/`stderr` and sets
  `value_redacted: true` instead.
* Without `argv`, a value-bearing grant is refused: a secret that cannot be placed anywhere the
  harness can read it back is the only use that keeps the rule.
* An approval-shaped grant (the owner answered a `choice`, no value) spends as
  `{ok:true, kind, choice}` — the choice *was* the grant.
* A handle works **once**; a second `use_secret` on it is refused. Handles are minted from OS
  randomness and bound to the turn that asked — they are valid for no other turn and no other bot,
  because each turn has its own hub.

The owner's card is unchanged by all of this: a `secret`/`vault.code` request draws the secure-entry
card both apps already draw, a `sudo`/`approval` draws the approval card, a `clarify` draws the
clarify card.

### Inbound `session/request_permission`

The agent's own permission requests take the same route. When an owner is attached, the ACP
request's options become the card's `choices` (`allow_once`→`once`, `allow_always`→`always`,
`reject_*`→`deny`, in that order; no `session` choice, because a harness grant is per-turn
by construction), the request carries the agent's `title`/`kind`/`toolCallId`, and the owner's
answer maps back to **the exact option id the agent offered**. A withdrawn or timed-out card
answers the agent with `cancelled` — a withdrawal is not consent and not a refusal. Without an
attached owner the previous headless behavior stands: the narrowest allow the agent offered is
answered automatically, and the `permission` event still carries the id a UI layer can answer
itself.

## The driver table

`duned/src/harness/drivers.rs` holds `DRIVERS: &[Driver]`. Each entry is a `const` struct: id, display
name, program, ACP transport (`acp` for a CLI that speaks ACP itself, `acp-adapter` for one reached
through an adapter), args, env, default model, capability flags, home strategy, model-config
location, config directory, the folder its per-bot skills live in, how its login works, and notes.

**Four harnesses, in this order**: OpenCode, `omp`, Codex, DeepSeek Harness (`dsh`).

| id | transport | a bot's own | config dir | skills | login | model |
|---|---|---|---|---|---|---|
| `opencode` | `opencode acp` | isolated (`HOME` + `XDG_*` → bot) | `.config/opencode` | `.claude/skills` | provider picker + key | `.config/opencode/opencode.json` → `model` |
| `omp` | `omp acp` | isolated (`HOME` + `XDG_*`, `PI_CODING_AGENT_DIR` → bot) | `.omp` | `.omp/agent/skills` | provider picker + key (`omp auth import`) | `--model <provider/model>` on the argv |
| `codex` | `codex-acp` (adapter) | isolated (`HOME` + `CODEX_HOME` → bot) | `.codex` | `.agents/skills` | ChatGPT login (`codex login`) or an API key | none (the model comes from Codex's catalogue) |
| `dsh` | `dsh --profile acp` | isolated (`HOME` + `DSH_HOME` → bot) | `.dsh` | `.dsh/skills` | provider picker + key (`.credentials.yaml`) | none (chosen in the profile's own configuration) |

`omp` also takes the binary from `OMP_BIN` when it is set, and `dsh` from `DSH_BIN`. Every driver names
one host-level login that every bot's home links to — see *Where each CLI keeps its own state* below.

**Install state is the binary's own answer.** `drivers::install_state` locates the program (`bin_env`,
else `PATH`) and runs `<program> --version` with a five-second deadline; a path that cannot say what
it is (a half-downloaded file, a shim that exits 1, a binary for another libc) is *not* installed —
it fails a turn later with a worse error. Answers are memoised for 30 s because the Providers page
asks per render.

**Codex has no ACP of its own.** `codex-acp` is the adapter OpenAI's ACP client and this host use: it
starts the Codex App Server and translates ACP to it over stdio. The entry's `program` is still
`codex` — `codex --version` is the install question, because an adapter with no CLI behind it is
useless — and `spawn_argv()` answers `codex-acp` with no arguments. Both are installed together from
the pinned npm packages in `deploy/docker/Dockerfile.full`; on a host where the adapter is missing, a
turn is refused in one sentence naming the install rather than spawning nothing. `codex-acp` is also
strict about the handshake: the client must send `notifications/initialized` after a successful
`initialize` (opencode and omp tolerate its absence) and `session/new`'s `systemPrompt.content` must
be an array of content blocks, or the turn fails with `Invalid params (-32602)`.

**Where each CLI keeps its own state**, inside a bot's harness directory (which is its `HOME`):

| id | environment | a bot's own | the one host-level login |
|---|---|---|---|
| `opencode` | `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_STATE_HOME`, `XDG_CACHE_HOME` | `.config/opencode/`, `.local/share/opencode/` | `harness/opencode/auth.json` → `bots/BOT/harness/.local/share/opencode/auth.json` |
| `omp` | `XDG_*`, `PI_CODING_AGENT_DIR` | `.omp/agent/` | `harness/omp/agent.db` → `bots/BOT/harness/.omp/agent/agent.db` |
| `codex` | `CODEX_HOME` | `.codex/config.toml`, sessions | `harness/codex/auth.json` → `bots/BOT/harness/.codex/auth.json` |
| `dsh` | `DSH_HOME` | `.dsh/profiles/`, `.dsh/skills/`, `.dsh/.credentials.yaml` | `harness/dsh/.credentials.yaml` → `bots/BOT/harness/.dsh/.credentials.yaml` |

`DSH_HOME` is the whole of DSH's per-bot state — profiles, sessions, skills and the credential file —
so pointing it at the bot's harness directory is the isolation, exactly as `CODEX_HOME` is for Codex.
Its `.credentials.yaml` is a flat `VARIABLE: secret` map (`DEEPSEEK_API_KEY: …`), not a provider-keyed
JSON document; an environment variable of the same name wins over the stored value. The host writes
one copy and links every bot at it, so one key serves the host.

`CODEX_HOME` is the driver directory itself on the host, which is what puts `auth.json` at
`harness/codex/auth.json`; inside a bot it is the bot's `~/.codex`. Codex's login is written with
`cli_auth_credentials_store = "file"` in that directory's `config.toml` (duned appends the line when
the file does not choose a store), because a container has no OS keyring and the file is the only copy
every bot's symlink can reach.

**Skills.** A bot's skills are written into the folder *its* driver reads: `opencode` reads
`~/.claude/skills` (where the host has always written them, so existing bots keep working), `omp`
reads its agent directory's `skills/` (`.omp/agent/skills` — its own highest-precedence provider;
it reads `.claude/skills` only at a *project* root, which is not where a bot's skills live) and Codex
reads `~/.agents/skills`. `bot_skills` reads `Driver::skills_dir`, so the panel's list and the
harness's own load are the same directory.

**What the flags mean.** ACP v1 makes text prompts, `session/update` streaming and accepting
`mcpServers` on `session/new` mandatory; everything else is optional. The table records what we have
observed. A capability nobody has seen on a given CLI is `false`, because claiming one we have not
seen is how a gateway sends `systemPrompt` to an agent that never advertised it and gets a validation
error instead of a turn. `probe` prints what the agent *actually* negotiates next to the table's claim
(`tableClaims` in `--json`), so the table is corrected from evidence rather than from memory.

**Seeing and moving a harness version from the apps.** `GET /v1/harness` (device-authenticated)
answers one row per driver: `id`, `display_name`, `installed`, `version` (what the binary printed for
`--version`, with `version_source` naming that), `built_version` (the `DUNEBOT_HARNESS_<ID>_VERSION`
the image publishes), `upstream_version` (the newest version the vendor publishes, or `null` when it
could not be learned), `relation` (`in-step`, `behind-image`, `behind-upstream`, `ahead-of-image`,
`differs`, `unknown`) and `update_available`. The upstream half is fetched once per driver per half
hour — the GitHub release feed for a `Release` driver, the npm registry's `dist-tags.latest` for an
`Npm` driver — so current image plus moved upstream is `behind-upstream` and gets an Update marker.
A failed lookup leaves the field `null` and the image pin is still compared; the board never invents
a version, and it reads no credential — there is no field in a row a key could travel in. The row's
one-line version span is `v<installed> · image <pin>` and nothing more: the vendor's number used to
sit on the same line as `→ <version>` and truncated there (`image 2.4.3 → 2.4…`) at the width of the
Settings row, so an available update names its target in the marker instead, and the job's own line
keeps `from → to` when it finishes.

`POST /v1/harness/{driver}/update` installs the newest release into `/data/harness` on the volume,
which `PATH` puts ahead of `/usr/local/bin`, so the update survives a container restart and a
recreate with the same volume. It answers `202` with a job
(`GET /v1/harness/{driver}/update/{job}` polls it) rather than streaming: an install can take
minutes, and a job id survives a dropped connection or an app relaunch. When it succeeds the old →
new version is in the job and the driver's warm children are closed, so the next turn spawns the
binary that was just installed.

**How a driver updates is a field of its table entry** (`Driver::update_source`), not an id a route
matches on:

| driver | source | what an update does |
| --- | --- | --- |
| `opencode` | `Release` | downloads `anomalyco/opencode`'s newest `opencode-linux-<arch>-musl.tar.gz`, verifies GitHub's published per-asset digest, unpacks `opencode` |
| `omp` | `Release` | downloads `can1357/oh-my-pi`'s newest `omp-linux-musl-<arch>`, verifies its `SHA256SUMS.txt` |
| `codex` | `Npm` | `npm install -g --prefix /data/harness @openai/codex@latest @agentclientprotocol/codex-acp@latest` |
| `dsh` | `Npm` | `npm install -g --prefix /data/harness @deepseek-ai/dsh@latest` |

A release update is a **download, never a build**: the runtime image has no compiler, so a `go`,
`bun` or Rust build inside the container is not an option — the vendor's published musl artifact is
the only thing that can be installed. Verification is mandatory and refusal is the default: the
digest is fetched over HTTPS before the artifact is written anywhere, a missing digest or a
mismatched one refuses with a sentence naming the asset, and a flaky network is never a reason to
skip the check. A driver whose architecture has no asset is refused by name. The installed binary is
written atomically (temporary file in the same directory, `fsync`, `0755`, rename) and the previous
one is kept as `<name>.previous`, so a bad update can be rolled back by hand. If the vendor's newest
release is *older* than what is installed, the update is refused rather than performed as a
downgrade. The board then reads the installed binary's `--version`, as it always has.

**Every harness updates from Settings on a normal install.** `codex` and `dsh` are npm packages, and
the full image carries the npm that came with its Node tree — linked onto `PATH` at build time and
probed there — so `npm install -g --prefix /data/harness` lands on the volume like any other update.
`npm` is in the image **for harness packages only**: nothing is built with it, there is no compiler,
and a package with a native addon still cannot be installed (which is why `omp` is a release binary).
The pins in `Dockerfile.full` are what a fresh container starts with, not a ceiling.

Two refusals are sentences, not errors in a log: a host that genuinely has no `npm` says so for the
npm drivers (a container built by hand), and a release
driver with no binary for this architecture says which architecture. An update is an optional
action, never a requirement for the image to run.

**Adding a harness is one struct entry and no other code change.** There is no `match` on driver id
anywhere in the gateway; `find()` scans the slice and every consumer reads the same fields. The test
`a_new_harness_is_one_struct_entry_and_no_other_code_change` compiles a brand-new entry against
exactly the API a real one uses — `validate`, `spawn_argv`, `home_env`, `model_config_path` — and
`validate()` is run over every entry in the table, so a broken entry fails where it is added:

```
driver `x` does not stream session updates; it cannot run a turn
driver `x` cannot receive mcpServers on session/new; host tools would be unreachable
```

Those two invariants are hard errors, not warnings: without them the harness is a process that cannot
do the one thing the gateway exists for.

## Oh My Pi (`omp`)

Oh My Pi — `can1357/oh-my-pi`, CLI binary `omp` — is a coding agent written in TypeScript and shipped
as a **bun-compiled single binary**. It is a full second harness, not a placeholder: a bot can be
bound to it and run a turn end to end.

### Transport

`omp acp` speaks Agent Client Protocol v1 over stdio, the same transport `opencode acp` uses, so it
goes through `AcpClient` unchanged (`duned/src/harness/acp.rs`). Its `initialize` answer (measured,
19.4.0) is:

```json
{"protocolVersion":1,
 "agentInfo":{"name":"omp","title":"omp","version":"19.4.0"},
 "agentCapabilities":{"loadSession":true,
                      "mcpCapabilities":{"http":true,"sse":true},
                      "promptCapabilities":{"embeddedContext":true,"image":true},
                      "sessionCapabilities":{"list":{},"fork":{},"resume":{},"close":{}}},
 "_meta":{"steering":{"supported":true}}}
```

That is where the table's flags come from: `images`, `embedded_context`, `session_load` and
`session_steer` are `true` because the agent advertised them; `system_prompt` is `false` (no
`sessionCapabilities.systemPrompt`), so the persona is prepended to the prompt exactly as it is for
`opencode`; `permission_requests` is `true` — the owner's report that `omp` prompts them is the
evidence, and the flags must agree with what a turn actually shows the app.

A pinned model rides the argv: `omp acp --model anthropic/claude-haiku-4-5`, and `session/new` then
reports it back as the session's `model` config option, so the pin is a fact about the session rather
than a file nobody re-reads.

### Config: the agent directory is the isolation

`omp` resolves one **agent directory** and keeps all per-user state in it (config, credential store,
sessions, skills). `PI_CODING_AGENT_DIR` names it outright; without it the default is
`$HOME/.omp/agent`, with `PI_CONFIG_DIR` renaming the `.omp` root. The driver sets both:

```text
HOME                → $DUNE_HOME/bots/<bot>/harness
PI_CODING_AGENT_DIR → $DUNE_HOME/bots/<bot>/harness/.omp/agent
PI_CONFIG_DIR       → .omp
```

`HOME` alone would usually be enough, and it is not relied on: `Command` inherits this service's
environment, so a `PI_CODING_AGENT_DIR` set in the unit file would leak into every bot and two bots
would share one credential store. Setting it explicitly makes the isolation a property of the table
rather than of the host.

### Credentials: what `omp` really reads

There is **no `auth.json`** for this harness, and this build does not pretend otherwise. `omp`
resolves a provider credential in its own order, and only these are files or variables:

| Source | Path (host-level) | Written by |
|---|---|---|
| `apiKey:` pinned on a custom provider | `$DUNE_HOME/harness/omp/models.yml` (then `.yaml`) | a person, by hand — this host never writes it |
| Stored login (API key or OAuth) | `$DUNE_HOME/harness/omp/agent.db` | `omp login <provider>` or `omp auth import -` |
| Provider environment variable | `ANTHROPIC_API_KEY`, `OPENAI_API_KEY`, `GEMINI_API_KEY`, … | whoever runs the daemon |

The host-level directory `harness/omp` **is** `omp`'s agent directory on this host: both the login
command and the import run with `PI_CODING_AGENT_DIR` set to it, so `agent.db` and `models.yml` sit at
its top. `Driver::auth_file` names that store file (`.omp/agent/agent.db`, relative to a bot's home),
which is how one host-level login is linked into every bot's own agent directory — the same one-login
shape as `opencode` and Codex — and `Driver::store` carries the paths, the command and the variable
names. A host-level `models.yml` is linked the same way into each bot's agent directory (a regular
per-bot file is left alone), so a model override such as `compat.reasoningDisableMode: none-effort`
applies to every omp bot without copying the file. The Agent runtimes row shows, for this host: the `models.yml` path and whether it exists, the
`agent.db` path and whether it exists, the provider variables and whether each is set, and the exact
command to sign in — with the agent directory made explicit, because `omp login` with a different one
would write a login this daemon never reads:

```text
PI_CODING_AGENT_DIR=/data/harness/omp omp login anthropic
```

`POST /v1/harness/omp/credentials` (the opencode-shaped writer) is refused with `use_provider_route`
in one sentence pointing at `PUT /v1/providers/omp/providers/{provider}`, which hands the key to
`omp auth import -`. A
value never appears: the panel reports *presence*, never content.

### Providers the picker may offer

`omp auth import` checks nothing: it stores a credential under whatever provider id it is handed. An
id `omp` does not know imports with exit 0, appears in `omp auth export`, and then lists no models —
a key written where nothing reads it. So the provider picker (`OMP_PICKER` in
`duned/src/harness/drivers.rs`) offers only **ids from `omp`'s own registry**, and the login route
refuses anything else with `unknown_provider` before running the importer.

Two of those ids are `omp`'s **built-in** OpenCode endpoints, and neither needs a `models.yml` entry:

| id | endpoint `omp` carries | the panel's label |
|---|---|---|
| `opencode-go` | `https://opencode.ai/inference/go/v1` (the documented `…/inference/go` root, OpenAI-compatible `/v1`) | OpenCode Go |
| `opencode-zen` | `https://opencode.ai/zen/v1` | OpenCode Zen |

That is why a Go login is *only* a credential: `omp models --json` answers `opencode-go/<model>`
selectors as soon as `agent.db` holds the key, and a bot pinned to `opencode-go/kimi-k3` selects it.
Writing `providers: {opencode-go: {baseUrl: …, apiKey: …}}` into `models.yml` would **shadow** the
built-in definition with a provider that has no model list — the row would offer a login nothing can
select — so the host does not write it. The bare id `opencode` is not one of omp's providers at all
(Zen is `opencode-zen`); it was offered once, and a key imported under it produced no models.

**Why the CLI's importer and not a writer.** The credentials are inside `agent.db`, a SQLite database
with its own schema and its own machine-encryption key (`omp auth key`). Writing it from Rust would
mean inventing that schema, so the host never touches the database: it pipes
`{"version":1,"credentials":[{"provider":…,"credential":{"type":"api_key","key":…}}]}` into
`omp auth import -` with the agent directory set — the CLI's own documented importer, the shape
`omp auth export` round-trips. The login command is still what the panel prints for a person at a
terminal; both write exactly where the harness reads.

### Models

`omp models --json` is its machine-readable listing and the source of the picker's list
(`source: driver-cli`, cached at `$DUNE_HOME/harness/omp/models.cache.json`, warmed at boot like every
other driver). Its answer is one document:

```json
{"models":[{"provider":"anthropic","kind":"chat","id":"claude-haiku-4-5",
            "selector":"anthropic/claude-haiku-4-5","name":"Claude Haiku 4.5",
            "contextWindow":200000,"maxTokens":64000,"reasoning":true}]}
```

Only `kind: "chat"` entries are offered (the same document also carries `tiny`, `stt`, `image` and
`embedding` models with `--kind all`, and a speech-to-text model cannot answer a chat), the id is
`provider/id` — the exact string a binding stores — and `contextWindow` becomes the composer's
denominator when it is not `null`. A recorded answer is replayed by
`Tests/…::omp_models_json_is_parsed_from_the_recorded_answer` from `fixtures/omp-models.json`.

The listing is **credential-gated**: with no usable credential `omp models --json` answers
`{"models":[]}` and the sheet says so, in `omp`'s own words, instead of showing the OpenCode stub:

> omp listed no models, because this host holds no provider credential it can use. Sign a provider in
> on the host (`omp login <provider>`, …) or set a provider API key in this daemon's environment, then
> reopen this sheet.

A prompt in that state fails with `-32603` and `"No model selected. Use /login, set an API key
environment variable, or create …/agent.db"` — which is the same fact, from the agent.

### Skills

`omp` discovers skills from several providers. The one that matters here is `native` (priority 100),
which scans **`<agent dir>/skills`**; the `claude` provider only reads `.claude/skills` at a *project*
root, so a bot's `~/.claude/skills` is invisible to it. The table therefore carries

```rust
skills_dir: Some(".omp/agent/skills")  // opencode: Some(".claude/skills"), codex: Some(".agents/skills")
```

and `bot_skills.rs`, the bundled-skill install and the Computer tab all ask the driver
(`Driver::skills_dir`, `skills::harness_skills_root`) rather than hard-coding a path. For an `omp` bot
a skill lives at `bots/<bot>/harness/.omp/agent/skills/<name>/SKILL.md`, which is exactly where its
`native` provider looks.

### On the image

`Dockerfile.full` bakes the **standalone musl release binary** (`omp-linux-musl-x64`,
checksum-pinned) exactly as it bakes `opencode`, and runs `omp --version` during the build. That pin
is the version a fresh container starts with, not a ceiling: Settings → Harnesses installs the
newest release binary from `can1357/oh-my-pi` into `/data/harness/bin`, verified against the
release's `SHA256SUMS.txt`, and `PATH` puts that directory first for every later turn. The npm
package is not used and could not be: its native addon (`@oh-my-pi/pi-natives-linux-x64`) is
glibc-only with no musl build, so `npm i -g @oh-my-pi/pi-coding-agent` on alpine fails at load time
with *"glibc-targeted native addons cannot be loaded on Alpine/musl even with gcompat"*. The release
binary has one shared dependency, `libstdc++` — the same one opencode needs — and the image keeps its
alpine base and its shell, with no compiler: the Node and npm in this image are for the npm
harnesses and their updates, not for building `omp`.

## Images the model can see

A picture a device attaches is stored **on the host**, and the stored message carries a *reference*
to it — `@image:<path>` on its own line, or a `📎 @file:<path> (mime, size)` line inside the
`📎 … — Attached Context —` block. `Sources/DuneKit/MessageAttachments.swift` is the Swift parser for
that shape; `duned/src/harness/images.rs` is the gateway's parser for the same shape. `run` accepts
both the references already inside the prompt text and explicit `--attach PATH` flags (repeatable),
and decides per turn:

**The negotiation decides.** ACP `initialize` says what the agent accepts
(`promptCapabilities.image`); the driver table claims what we believe (`Capabilities.images`). When
the two disagree the **negotiation wins** and the `attachments` event says so: a stale table must
not stop the model from seeing a picture, and an agent that negotiated `promptCapabilities.image`
`false` gets text no matter what the table claims. (OpenCode 2.4.2 negotiates `prompt.image=true`,
so the table's `images:false` there is stale evidence waiting for a probe to correct it — the
negotiation is the only thing that outranks the table.)

**The `image_blocks` route** (negotiated `true`):

* each picture becomes one ACP content block — `{"type": "image", "data": "<base64>",
  "mimeType": …}` — sent after the request text in the same `session/prompt` frame;
* a whitelist: png, jpeg, heic, heif, webp — and the bytes must *be* the claimed type. The magic is
  checked (PNG signature, JPEG `FF D8 FF`, WebP `RIFF…WEBP`, HEIC/HEIF `ftyp` brand), so a binary
  named `.png` is refused rather than sent to the model as `image/png`;
* caps: at most **4 images per turn**, at most **8 MiB each** (the upload route's own cap), and
  **24 MiB total** across the turn's images;
* every refusal is a text line appended to the prompt — `[attachment not sent: <name> — <reason>;
  the file is at <path>, readable with fs_read in "base64" mode]` — covering too large, wrong type,
  missing file, over the per-turn count, over the budget. Never a crash, never a silent drop;
* the file is also granted to `fs_read` (base64 mode) for that turn, so the agent can still process
  a picture it was refused as a block.

**The `text_fallback` route** (negotiated `false`): no pretending. One short text block is
**prepended**, naming every attachment and its host path, and every file is granted to `fs_read` in
`base64` mode — the agent can decode, convert or read the picture, it just does not receive the
pixels in-band. Which route ran, and why, is on the `attachments` event.

**A correction sent mid-turn runs the same pipeline.** A steer is a second `session/prompt` on the
session the turn already opened, and it may name attachments of its own — a screenshot the owner
sends while the bot is working. It is parsed and planned exactly like the turn's first prompt: the
references come out of the text, the same negotiated route decides image blocks or the fallback
notice, the files are granted to the turn's token, and the `attachments` event carries
`steer: true`. Before 0.11.31 the words were forwarded verbatim, so such a picture arrived as one
`@image:` line of text the model could not open (2026-12-08).

**What is deliberately not done.** No EXIF re-encode: stripping metadata means re-encoding, which
needs an image codec crate — a larger dependency than this whole slice, for a transformation that
risks corrupting a picture we cannot verify afterwards. The original bytes are forwarded, and the
size cap bounds the exposure instead. A document (`@file:` of a PDF, XLSX, …) is never sent as an
image block even on the image route: it is refused with a reason and exposed through `fs_read`.

**The honest limit.** A harness without image support can still *work with* a picture — read its
bytes, decode them, shell out to a converter — but it cannot *see* it: the model's context receives
text about the file, not the pixels. Whether a driver truly accepts blocks is the negotiation's
answer, not an assumption; `duned harness probe <driver>` prints what it negotiated.

## The model catalogue

A model is a name in a bot's binding, and the host serves the list to choose from itself — no
involved. Two routes, one body:

```
GET /v1/models                    the host's catalogue
GET /v1/models?bot=aria           …with this bot's pin as `current`
GET /v1/models?driver=opencode    …for a named driver
GET /v1/harness/{driver}/models   the same body, with no bot in it
```

```json
{
  "driver": "opencode",
  "source": "driver-models",
  "authoritative": true,
  "bot": "aria",
  "current": {"id": "opencode-go/deepseek-v4.1-flash", "provider": "opencode-go", "label": "deepseek-v4.1-flash"},
  "default": "opencode-go/deepseek-v4.1-flash",
  "options": [{"id": "…", "provider": "…", "label": "…", "default": true}]
}
```

**Where the list comes from**, most authoritative first — and `source` says which one won:

1. `driver-models` — the model registry the CLI caches in its own home
   (`harness/<driver>/.cache/opencode/models.json`, the models.dev document `opencode` writes). When
   the host also holds `auth.json` (the one login every bot shares), only the providers named there are
   kept: a model with no credential cannot run, and offering it is a choice that fails after it is made.
2. `driver-cli` — the driver's own command, `opencode models --standalone`, run with a 4 s deadline
   and the host-level driver home (`HOME`, `XDG_DATA_HOME`, …) so it reads the same `auth.json` the
   turns do. For `omp` the command is `omp models --json`, run with that driver's own environment
   (`PI_CODING_AGENT_DIR`), whose document also carries each model's `contextWindow` (see
   *Oh My Pi → Models*). Its answer is the list the CLI itself would print, so this source is `authoritative`.
   One non-empty, whitespace-free line is one `provider/model` id; `provider` is everything before the
   first `/` and the rest is the model. The answer is cached for ten minutes at
   `harness/<driver>/models.cache.json` (mode `0600`), and the cache is discarded when `auth.json`'s
   mtime changes, so signing a provider in is visible on the next open. A missing binary, a non-zero
   exit, an empty answer or a missed deadline falls through to the next source. `opencode auth list`
   is not consulted: on the CLI this host runs it prints display labels ("OpenCode Go"), not the
   provider keys the ids use; `auth.json`'s keys are the machine-readable answer.
3. `driver-config` — the driver's own config (`harness/<driver>/.config/opencode/opencode.json`):
   `provider.<name>.models` when it declares any, plus whatever `model` it pins.
4. `builtin` — four well-known entries, when the driver has told us nothing (never installed, never
   signed in). The answer then carries `"authoritative": false` and a `note` saying so, the page labels
   it `built-in list`, and **nothing is refused**: the host has no list to judge by.

**A configured provider the CLI omits is still selectable.** The keys of `auth.json` are the
providers this host holds a credential for. If `opencode models` lists none of a configured provider's
models (a common shape: the anonymous `opencode/*` entries come back, the paid `opencode-go` ones do
not), the host keeps the CLI's list and appends one entry for that provider taken from the bot's pin,
else the driver config's `model`, else the built-in default for the provider. The answer stays
`"source": "driver-cli"` and `"authoritative": true`, with a `note` that names the added id and says
where it came from — so `opencode-go` is always on the sheet.

**What `authoritative` means now.** It still means "the driver itself answered", but it no longer
means "anything outside this list cannot run". A `PATCH` model is accepted when the catalogue lists it
*or* when its `provider` is a key in `auth.json` — the owner may know a model the driver's `models`
command has not printed. A bare id (no `/`) is accepted too: it names no provider, so the driver
decides what it means. The one remaining refusal is an explicit `provider/model` whose provider is in
neither `auth.json` nor the catalogue (`422 unknown_provider`), with a sentence naming the model, the
provider, the driver and the providers it does know. A stub catalogue has no such providers, so it
refuses a `provider/model` that is not one of its own entries — an `opencode-go/…` id is refused for
`dsh`, whose model is chosen in its own profile, and nothing is refused for an id that names no
provider. `dsh` and `codex` no longer fall back to OpenCode's four-entry stub: a list belongs to the
driver it describes.

### What a non-authoritative catalogue means

`"authoritative": false` is the one field a caller needs before it believes anything else in the body.
It says the list did **not** come from the driver: the host is quoting its four-entry built-in stub
because the driver has told it nothing (never installed, never signed in, no cached registry and no
answer to `opencode models`). Three
consequences, and the apps honour all three:

- **`current` may be null while a model is still clearly in play.** `current` is the bot's *pin*. A
  host that has never had a model set answers `current: null` beside `default:
  "opencode-go/deepseek-v4.1-flash"` and a `note` — so a client that reads only `current` shows no
  model on a host that is running one. The composer's pill therefore names the pin, else `default`,
  else `driver`, and the picker ticks the same entry; `current` is never the only field read.
- **The list is a menu, not an authority.** OpenCode's stub refuses nothing on the strength of its
  four rows: a model picked from it is written even when the four entries do not name it (the CLI's
  real list arrives later, and the owner may know one), so the host does not refuse a well-formed name
  a four-entry list has simply not seen yet. What a stub does decide is whether the id could belong to
  that driver at all: OpenCode's four are OpenCode's, so a `dsh` bot is not offered them and an
  `opencode-go/…` id is refused for it.
- **The `note` is the host's sentence, and it is shown.** It says why the list is short and what to do
  about it ("… sign the driver in and reopen this sheet."). Both sheets print it as a line above the
  options, which they still list in full; a caveat that folded the menu away would trade a wrong answer
  for no answer. The exact string is `BUILTIN_NOTE` in `duned/src/model_catalogue.rs`, quoted by
  `docs/HARNESS.md` and drawn by the sheets, so the code and the docs cannot drift.

**The pin.** `PATCH /v1/bots/{bot}` takes `model` (and `effort`; see below), writes it to
`binding.json` and merges it into the driver's own config, so the next turn runs the new model. The
roster (`GET /v1/bots`) reports `model` and `effort` for every bot, which is where the apps read them
back — there is no second read route to disagree.

**Effort** (`minimal`, `low`, `medium`, `high`, `xhigh`, `max`, `ultra`, `none`; `default` clears it) is
recorded in the binding and surfaced in the roster. Neither driver in the table documents an effort key
in its config, so the host does not write one: a guessed key is how a CLI stops starting. The field is
there so the day a driver grows the knob there is one place to translate it.

**Effort and the aux/vision model are in the binding, beside `model`**, and the sheet's two reads are
answered by the host itself: `GET /v1/bots/{bot}/model-settings` answers `{effort, efforts[],
vision_provider, vision_model, vision: {provider, model}, aux_model}` from `binding.json` (`effort`,
`aux_model`; no `config.yaml` read) and its `PUT` writes through the same
`bot_admin::edit` that `PATCH /v1/bots/{bot}` calls. `aux_model` is `null` — the apps' `auto` — for
"Inherit the bot's model", else a `provider/model` id the catalogue accepts; an unknown level is
refused with `` `turbo` is not an effort level (one of: minimal, low, medium, high, xhigh, max, ultra,
none) ``.

## Per-bot binding

```
$DUNE_HOME/bots/BOTID/harness/binding.json
{
  "harness": "opencode",
  "model": "anthropic/claude-sonnet-4",
  "persona": "You are Aria, the shop's support bot. Be brief."
}
```

* A missing file is the **default binding** (`opencode`); `run` says so on stderr so nobody is
  surprised by which harness a bot used.
* An unknown `harness` id is a **hard error** that lists the known ids. A typo must never quietly boot
  a different harness with a different login.
* `model` is written into the driver's own config file *merged*, never clobbering it: that file also
  holds the provider login. A file that exists but is not a JSON object is left exactly as it is and
  the turn fails with a message saying so.
* **`model` belongs to the driver beside it.** The id is a `provider/model` the *harness* runs, so a
  `PATCH` that changes `harness` drops a model the new driver does not offer — it is cleared, not
  carried, and the answer says so in `model_note` ("the model was cleared because it belongs to the
  previous harness"). The previous driver's config file in the same home loses its `model` key too, so
  a later switch back cannot read it as a pin nobody chose. A change with no `model` and no `harness`
  never touches it. The same rule holds wherever a model is written: `create`, the web form and the
  model picker (`POST /app/bots/{bot}/model`) all validate against the driver before storing, an
  import writes its binding with no model at all, and a persona save cannot carry a foreign id back
  over a repair that has already cleared it. An import of a bot that already exists never rewrites
  its binding at all.
* **A read never reports a model from another driver.** `GET /v1/bots`, `GET /v1/bots/{bot}` and the
  model sheet (`GET /v1/models?bot=…`) report `model: null` when the stored id is not one that driver's
  catalogue offers, and the two bot reads add a `model_note` sentence — the pill then shows the
  driver's own default instead of a provider that is not going to answer, and the web app's list and
  composer follow the same rule. The daemon logs it once per bot (`model: BOT carried ID from another
  driver; showing the driver default`) so the stale file is still visible to an operator.
* **A wrong binding is repaired once, at boot.** After the catalogues are warmed, `duned` clears a stored
  `model` that its driver's catalogue positively does not offer (the driver is its own evidence: a list
  it answered, or the empty answer of a driver that keeps its model in its own profile) and writes
  `bots.model_cleared` to the audit log, naming the bot (`profile`) and the cleared id (slugged, in
  `reason`). It never guesses a replacement — the bot runs the driver's own model afterwards, which is
  what a binding with no `model` has always meant. The pass is idempotent, and it leaves alone anything
  the host has no evidence about: a bare id, a provider this host is signed in to, or OpenCode's short
  built-in stub.
* `persona` is capped at 32 KiB — it is re-sent with every turn.
* `effort` and `aux_model` are the model sheet's two other answers, in the same file: `effort` is one of
  `minimal`/`low`/`medium`/`high`/`xhigh`/`max`/`ultra`/`none` (absent is the driver's default), and
  `aux_model` is a model id or absent for "inherit the bot's model". Both are written by
  `PATCH /v1/bots/{bot}` and reported by the roster.
* `bot_id` becomes a path segment, so it is validated as one: letters, digits, `-`, `_`, ≤ 64 chars.

**The home is the isolation boundary.** Every harness process for `BOTID` gets
`$DUNE_HOME/bots/BOTID/harness` as `HOME`, plus that driver's XDG variables pointing inside it. One
bot's process cannot see another's session, config or workspace, and the MCP file tools are confined
to `workspace/` inside that same directory.

The **provider login is not one of the things that home isolates** — see the next section. There is
one of those for the whole host.

## Provider logins

A harness cannot answer until its CLI has a provider credential, and the only way to give it one used
to be `opencode auth login` in a shell **on the host** — a container the owner may never shell into.
So the daemon owns the login, and the apps can write it.

### `/v1/providers`: one shape for the three harnesses

The Providers panel is drawn from a single route. It answers **exactly three drivers**, in table
order, each with its install state and its login:

```
GET /v1/providers
{
  "drivers": [
    {"id": "opencode", "label": "OpenCode", "installed": true, "version": "2.4.3",
     "transport": "acp", "acp_installed": true,
     "login": {"state": "ready", "account": "opencode-go",
               "setup": {"kind": "provider-picker", "url": null, "code": null,
                         "instructions": "…", "providers": [{"id": "anthropic",
                                                              "label": "Anthropic",
                                                              "has_key": true}]}}},
    {"id": "omp", …},
    {"id": "codex", "label": "Codex", "version": "codex-cli 0.172.0",
     "transport": "acp-adapter",
     "login": {"state": "none", "account": null,
               "setup": {"kind": "chatgpt", "url": null, "code": null,
                         "instructions": "…"}}}
  ],
  "count": 3
}
```

`state` is one of `none`, `pending`, `ready`. `transport` is `acp` for a CLI that speaks ACP itself and
`acp-adapter` for Codex, which is reached through `codex-acp`. `setup.kind` is `chatgpt`,
`provider-picker` or `config-file`; a picker carries its `providers` array, everything else does not.
`version` is the first line of `<program> --version`, cached per process.

```
POST   /v1/providers/{id}/login               → 202 {login_id, url, code, instructions}
GET    /v1/providers/{id}/login/{login_id}    → 200 {state, account, detail}
POST   /v1/providers/{id}/login/cancel        → 200 {state, account, detail}
PUT    /v1/providers/{id}/providers/{provider}   {key} → 200 {driver, provider, mask, stored, path}
DELETE /v1/providers/{id}/providers/{provider}   → 200 {driver, provider, deleted, cleared}
GET    /v1/providers/{id}/models              → that driver's own catalogue (`model_catalogue`)
```

Every refusal is one sentence with a stable `error` code. A key is written where its CLI actually
reads it, is never answered back as a value (only `mask`), and the file is `0600` from creation.

| driver | `POST …/login` starts | secret lands in | written by |
|---|---|---|---|
| `codex` | `codex login --device-auth` | `harness/codex/auth.json` | that child, or `POST`/`PUT` with an API key (`OPENAI_API_KEY` in the same file) |
| `opencode` | nothing — the picker is the flow | `harness/opencode/auth.json` (`{provider:{type:"api",key}}`) | `credentials::set`, 0600 |
| `omp` | nothing — the picker is the flow | `harness/omp/agent.db` (the CLI's encrypted store) | `omp auth import -` with the key on stdin |

**Codex's flow, step by step.** `POST /v1/providers/codex/login` spawns `codex login --device-auth`
with `HOME`/`CODEX_HOME` at `harness/codex`, reads its stdout and stderr **as they appear**, and
answers `202` with the link and the one-time code it printed:

```json
{"login_id": "lgn_…", "url": "https://chatgpt.com/auth/device", "code": "WDJB-MJHT",
 "instructions": "Open the link and enter the code — this sheet flips on its own."}
```

The poll reads `harness/codex/auth.json` on every request and answers `ready` with the account that
file names as soon as it lands (the `email` claim of the ChatGPT id token, else its account id, else
"API key"). `cancel` kills the child.

**A link with no code is a complete answer**, not a failure. Some Codex builds only offer the
localhost-callback flow; then `url` is returned alone, `code` is `null`, and `instructions` says
plainly that no code is needed — the answer never invents a code. That flow needs the browser to come
back to port 1455 on this host, which is why the sentence names it: forward the port (`ssh -L
1455:localhost:1455`) or use the API key instead.

**A flow that cannot finish says so.** If `codex login` prints neither a link nor a code (device login
disabled for the account, for instance), the start route answers `409 login_unavailable` with one
sentence that offers the API-key path. If a flow prints a link and nobody approves it, the poll stops
reporting `pending` after fifteen minutes and answers `none` with the same sentence. Nothing is left
spinning.

**`omp` has no plain credential file.** Its logins live in `~/.omp/agent/agent.db`, encrypted with its
own master key, so the host never writes that file: it hands the key to `omp auth import -`, which is
documented by the CLI and is what `/app/providers` does with a typed key. The host keeps a
`providers.json` index beside it (provider ids, masks, times — never a key) so the picker can say
`has_key` without decrypting anything. `omp` has no per-provider delete: `DELETE` clears a
single-provider store, and refuses in one sentence when it holds more than one.

### The older credential routes

`/v1/harness/providers` and `/v1/harness/{driver}/credentials` still exist for `opencode`, whose
`auth.json` this host has written since the first slice. They refuse `omp` and `codex` in one sentence
pointing at the `/v1/providers/...` route, because their writer produces opencode's document shape and
would either be ignored or corrupt another CLI's store.

```
$DUNE_HOME/harness/opencode/auth.json        the login, 0600, in the shape `opencode` itself reads
$DUNE_HOME/harness/opencode/meta.json        labels and set-times, 0600 (never a value)
$DUNE_HOME/bots/BOT/harness/.local/share/opencode/auth.json
                                             → symlink to the file above
```

**One credential, every bot.** The login is *host-global and per driver*: `opencode` has one API
login on this machine, and **every bot on the host that runs `opencode` uses it**. Each bot's own path
is a **symlink** to the one file, made when the bot's home is prepared (`binding::prepare`) and
re-made after every write, so there is no per-bot copy to drift, no per-bot override to get wrong, and
rotating the key is one write rather than one per bot.

The file is exactly what the CLI writes for itself — a top-level object keyed by provider id:

```json
{
  "anthropic": { "type": "api", "key": "sk-ant-…" },
  "openai":    { "type": "api", "key": "sk-…" }
}
```

Our own bookkeeping (the label, the time) lives beside it in `meta.json`, so a field `opencode` does
not know can never make its parser reject the login.

**Any provider id `opencode` accepts can be configured.** The key of that object *is* the provider
id, and it is what both the route and the apps store, list and show back — so a provider this build
has never heard of is a normal case rather than an unsupported one. The picker in the apps and on
`/app/providers` offers a suggested list (`anthropic`, `openai`, `google`, `github-copilot`,
`openrouter`, `xai`, `deepseek`, `groq`, `mistral`, `azure`, `opencode-go`), and a field beside it
takes a free-form id; **the typed id wins** when it differs from the selection
(`ProviderCatalog.chosen(picked:typed:)`, and `provider_other` over `provider` in the web form). The
routes check the *shape* of the id, never membership — `credentials::set` writes whatever slug it is
given and `list` reads back the key that is actually in `auth.json`, which is why the masked row
shows the id (`opencode-go`) and not a display name that would hide it.

### Routes

Host-scoped — there is **no bot id in any path**, because the credential is not a bot's. All three sit
behind the same bearer/device gate as the rest of `/v1`:

```
GET    /v1/harness/providers                      → {drivers:[{driver,displayName,installed,
                                                     supported,path,providers:[{provider,label,
                                                     mask,kind,updated_at}]}], maxKeyBytes}
POST   /v1/harness/{driver}/credentials            {provider,key,label?,replace?}
                                                  → 200 {driver,provider,label?,mask,stored,
                                                         installed,configured,message,check,path}
                                                    409 credential_exists       (no `replace`)
                                                    409 credentials_unparsable  (file left as it was)
                                                    422 unknown_driver / invalid_provider /
                                                        invalid_key / invalid_label /
                                                        no_credential_file
DELETE /v1/harness/{driver}/credentials            → {driver,removed,configured:false}
DELETE /v1/harness/{driver}/credentials/{provider} → {driver,provider,removed,configured}
                                                    404 credential_missing
```

* **The answer never contains the key.** A mask (`••••` plus the last four characters, or `••••`
  alone for a short key) is the only form it leaves the daemon in.
* **A refusal never echoes the body.** Neither the driver id nor the provider value is quoted back:
  both are fields a key ends up in when someone pastes into the wrong box.
* **A second entry for a provider that is already there is refused** (`409 credential_exists`) unless
  the caller sends `replace: true`. Silently overwriting the only working login on the host is the one
  mistake this route must not make by default. Adding a *different* provider always keeps the first.
* **A file that is not a JSON object is never rewritten** — it may be the only copy of a login.
* **The write is atomic and private**: a temp file created `0600` (not `chmod`ed afterwards),
  fsynced, renamed over the target. No version of the file was ever world-readable, and a driver
  reading mid-write sees the old file or the new one.
* Every write and delete appends one `audit.jsonl` line — `harness.credential_set` /
  `harness.credential_removed` — carrying the driver, the provider id and the outcome. The audit
  record has no field a value could travel in.

### The check after a write

`saved` is not `accepted`. After a write the daemon starts the driver with the login in place and
speaks the same ACP `initialize` handshake `duned harness probe` uses, in a throwaway home whose
credential path is a symlink to the real file. The answer separates the two facts:

* `stored: true` — the credential is on disk (it always is, on a 200);
* `installed` — the CLI is on `PATH`;
* `configured` — the CLI accepted it (started and answered the handshake);
* `message` — the driver's own words, **scrubbed** of anything the stored file holds before they are
  returned.

The check creates no session and sends no prompt, so it cannot prove the *provider* will accept the
key: only a turn can. The `message` says so in as many words rather than implying more than was tested.

### From a shell

```
duned auth set opencode anthropic      # key from stdin, or a prompt with echo off
printf '%s\n' "$KEY" | duned auth set opencode anthropic
duned auth list                        # drivers, provider ids, masks — never a value
duned auth rm opencode anthropic       # one provider
duned auth rm opencode                 # every provider for that driver
```

The key is **never an argument** (an argument is in `ps`, in the shell's history file and in whatever
compose file someone copied it into) and is never printed. `set` runs the same check the route runs.

### In the apps

Settings → **Agent runtimes** (Mac and iPhone), and **Agent runtimes** in the browser app's settings:
one masked list, one form, one delete. `POST` goes through
`BotEventsClient`/`AppModel`; the field is a platform `SecureField` on both apps and a
`type="password"` input on the web page, which carries the session's CSRF token and no inline script.
A host older than these routes (`404`/`405`) says "this host does not take harness logins from an app
yet — update it" instead of showing a status code.

### What a host owner can and cannot recover

* **Can**: read the key. `$DUNE_HOME/harness/<driver>/auth.json` is `0600` and it is the owner's file
  — `cat` it, copy it to a password manager, or delete it. Anyone who can read that file (root, the
  service user) has the credential; that is the point of the file, and why it is not in a chat log.
* **Can**: rotate it. One `POST` (or `duned auth set`) rewrites the file and every bot's symlink
  follows it on the next turn. Nothing per bot has to be touched.
* **Cannot**: recover a value from anything the daemon ever *answered*. A mask is four characters and
  a label; the check's message is scrubbed; the audit line carries names. There is no route, log line
  or response that will read a stored key back — so a lost key must be replaced at the provider, not
  retrieved from here.
* **Cannot**: use a bot to read another bot's login *through the apps* — there is only one login per
  driver, so there is nothing per bot to leak. A bot's own process can read the file it is given (the
  CLI must, to use it), which is why the file is the security boundary and why its mode matters.

## Creating the first bot on a fresh container

A freshly installed Dunebot host has no `profiles/` directory at all — and
until this route existed that meant `GET /v1/bots` answered with an empty list forever. Bots are now
created on the host itself. One bot is one binding file plus one home:

```
$DUNE_HOME/bots/BOT/harness/binding.json    the harness, model and persona a turn reads
$DUNE_HOME/bots/BOT/harness/workspace/      where the bot works
$DUNE_HOME/bots/BOT/harness/.config/…       the driver's own config, when a model was named
```

The roster (`GET /v1/bots`) reads exactly that, so a bot created here appears in the apps and in the
browser app immediately, with its harness and model.

### By API

Every route sits behind the same bearer gate as the rest of `/v1`. On the host itself that bearer is
`<state>/local.token`:

```bash
TOKEN=$(cat ~/.local/share/duned/local.token)      # or: cat /state/local.token in a container

# Create. `name` is required; persona, harness and model are optional.
curl -sS -X POST http://127.0.0.1:8788/v1/bots \
  -H "Authorization: Bearer $TOKEN" -H 'Content-Type: application/json' \
  -d '{"name":"aria","persona":"You are Aria. Be brief.","harness":"opencode","model":"anthropic/claude-sonnet-4"}'
# 201 {"bot":"aria","name":"aria","harness":"opencode","model":"anthropic/claude-sonnet-4",
#      "persona":"You are Aria. Be brief.","bound":true,"live":false,"answering":false,"home":"…","config":"…"}

curl -sS http://127.0.0.1:8788/v1/bots/aria -H "Authorization: Bearer $TOKEN"    # read one
curl -sS -X PATCH http://127.0.0.1:8788/v1/bots/aria -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' -d '{"model":null}'                        # back to the driver's model
curl -sS -X DELETE http://127.0.0.1:8788/v1/bots/aria -H "Authorization: Bearer $TOKEN"
# {"bot":"aria","deleted":true,"home":"…","messages_removed":2}
```

| field | rule |
|---|---|
| `name` | required; lowercase letters, digits, `-` and `_`, at most 64, starting with a letter or digit. Surrounding whitespace is trimmed first, so a form field that arrives with a newline still names the bot it looks like. A name is a directory, so `/`, `..` and anything else that is not a slug is refused (`422 invalid_name`). |
| `harness` | a driver id from the table (`opencode`, `omp`). An unknown one is `422 unknown_driver` and the message lists the ids that exist. `driver` is accepted as the same field. |
| `model` | optional. Omitted or `null` means **the driver decides** — nothing is written into its config, and the roster shows `null`. |
| `persona` | optional; at most 32 KiB. Stored in the binding, which is where every turn reads it. |
| a name already taken | `409 bot_exists`. |

`PATCH` takes the same fields; an absent field is left alone and an explicit `null` clears it. Edits
and deletes are refused with `409 turn_running` while the bot is answering.

**Defaults.** With no `harness`, the host picks the first driver in the table whose program is an
executable file on `PATH` — the binary is probed, never guessed, because a host that cannot run a
driver must not be handed a bot bound to it. With nothing installed the create is a `422 no_driver`
naming the programs it looked for; name a driver explicitly to write a binding before its CLI lands.

**Deleting** removes the bot's directory (binding, home, workspace, its login) together with
everything this host recorded for it: its transcript rows in `bridge.db`, its stored session id, its
card snapshots, the browser app's own log and shelf, and any `disabled` marker — so a later bot with
the same name starts empty. `messages_removed` is how many transcript rows went.

### In the browser

Open `http://<host>:8788/app`, sign in with a pairing code (`duned pair`) or the local token, and the
bots page carries a **New bot** form: name, harness (default "first installed driver"), model and
persona. Submitting posts to `/app/bots` — the same implementation the API route calls — and returns
to the list with the bot as its first row.

Deleting has a confirm step that needs no JavaScript: each row links to `/app/bots/BOT/delete`, which
renders the question and a `POST` form carrying the session's CSRF token and `confirm=delete`. A
link, a prefetch or a crawler therefore cannot delete a bot.

With no drivers installed at all, install one first (`opencode` on `PATH` inside the container, or
mount it in) and check it with `duned harness probe opencode`, which spawns it and prints what it
negotiates.

## Host tools (MCP)

Streamable HTTP on `127.0.0.1:<ephemeral>`, path `/mcp`, JSON-RPC 2.0. Methods: `initialize`, `ping`,
`tools/list`, `tools/call`, notifications (`notifications/initialized` → 202). Batches are accepted;
an unknown method is `-32601`.

| tool | arguments | returns |
|---|---|---|
| `host_time` | — | `now_unix`, `now_iso8601` (host zone), `utc_offset_minutes`, `host` |
| `fs_list` | `path` (default `.`), `depth` 1–3 | `path`, `entries[{name,path,kind,size}]` (`kind`: `file`/`dir`/`symlink`), `truncated` (cap 500) |
| `fs_read` | `path`, `mode` (`text` default, `bytes`, `base64`), `max_bytes` 1 MiB cap (default 64 KiB; binary modes default 1 MiB, cap 8 MiB) | `path`, `size`, `bytes_read`, `truncated`, `is_binary`, plus `text` (text mode), `bytes` (bytes mode) or `base64` (base64 mode) |
| `shell_exec` | `argv` (1–64 strings, each ≤ 4 KiB), `timeout_ms` ≤ 120 s (default 10 s) | `exit_code`, `stdout`, `stderr`, `truncated{stdout,stderr}`, `timed_out`, `duration_ms` |
| `bot_state` | — | `bot`, `driver`, `model`, `workspace`, `harness_home`, `turn_active` |
| `memory` | `action` (`list`/`add`/`replace`/`remove`), `text`, `match` | reads or edits the bot's own `memory.md`: the same document the Memory pane saves and the turn replays. Entries are the `§`-separated blocks; a `replace`/`remove` must name exactly one entry, and a write over the 64 KiB document ceiling is refused with the previous memory left in place |
| `ask_owner` | `kind`, `prompt`, `options?`, `detail?` | blocks until the owner answers — see *Asking the owner* |
| `use_secret` | `handle`, `argv`? | spends one handle; the value rides one child's environment, never the result |

Tool failures are `isError: true` **results**, not protocol errors, so the model can read the sentence
and retry.

### Path confinement

`fs_list`/`fs_read` resolve every path inside the grant's workspace and refuse, in this order:

1. an empty path or one containing NUL;
2. an **absolute** path (`/etc/passwd`);
3. any `..` or root component — refused before the filesystem is touched;
4. a **symlink at any depth**, whether it points inside or outside. Refusing to follow links at all is
   simpler to keep right than checking where each one leads; `fs_list` reports a link as `kind:
   "symlink"` and does not descend it;
5. as the last word, `canonicalize` + `starts_with(root)`.

The one exception is exact: an **absolute** path is served only when it canonicalizes to one of the
turn's granted attachment files (`Grant.attachments`) — the files the owner attached and the prompt
named — and never through a symlink. The grant is per file, not a pass, so `/etc/hostname` is refused
even while a granted `/srv/dune/profiles/cody/images/upload_a.png` is served. Binary modes refuse
an over-cap read instead of truncating it: half a picture is not a picture, and the error says how to
raise `max_bytes`.

### `shell_exec` is argv, never a string

The gateway builds no shell. `argv` is passed to `Command::new(argv[0]).args(argv[1..])` with no
interpolation anywhere, so a model response cannot become part of a command. A string argument is
refused by shape:

```
`argv` must be an array of strings (argv only — there is no shell, so no command string)
```

Consequences, stated plainly: globs, pipes and `$VAR` are not expanded (`printf %s '$HOME'` prints
`$HOME`); a caller that explicitly names `sh -c` is choosing a shell, and the tool's contract is what
prevents *our construction* from being injectable. Output is capped at 64 KiB per stream and the
process is killed when `timeout_ms` expires.

## The per-turn token rule

* One token per turn, minted from 256 bits of OS randomness, held in `TokenStore` with the grant it
  authorises: bot id, driver, model, workspace, harness home.
* It is minted **after** the child is running and **immediately before** the `session/new` frame that
  carries it; it reaches the child only in that frame's `mcpServers[].headers`.
* It **expires when the turn ends**: `TurnToken::end()` on the success path, `Drop` on every error
  path, plus a hard one-hour ceiling for a turn that wedges. After that every request is `401`.
* It is **scoped to the bot**: the identity every tool reports comes from the token, never from the
  request body. A token for bot A resolves to A's workspace, so `../bruno/…` and `/abs/path` are
  refused by the same confinement rule, and there is no field that can widen it.
* It **never appears in a log**: `Debug`/`Display` for `TurnToken` redact it, no code path writes it to
  stderr, and the integration test asserts that neither stdout nor stderr contains `Bearer `.

`duned harness run` is headless, so when the agent asks for permission the gateway answers with the
narrowest allow the agent offered (`allow_once` over `allow_always`); a UI layer answers the same
`permission` event itself — that is why the ACP client surfaces the request's own JSON-RPC id instead
of enforcing a policy.

## Files

| file | what lives there |
|---|---|
| `duned/src/harness/acp.rs` | ACP v1 client: framing, id correlation, notifications, typed `initialize`, updates, permission events, timeouts, SIGTERM→SIGKILL |
| `duned/src/harness/drivers.rs` | the driver table and its validation |
| `duned/src/harness/mcp_host.rs` | loopback MCP server, token store, the eight tools (`host_time`, `fs_list`, `fs_read`, `shell_exec`, `bot_state`, `memory`, `ask_owner`, `use_secret`), path confinement |
| `duned/src/harness/owner.rs` | the owner channel: `ask_owner`'s blocking, queueing, timeout, grants and the secret rule |
| `duned/src/harness/images.rs` | attachments on a turn: reference parsing, caps, refusals, image blocks or the text notice |
| `duned/src/harness/binding.rs` | per-bot binding, per-bot home, model merge |
| `duned/src/harness/mod.rs` | `probe`, `run_turn`, `duned harness …` |
| `duned/tests/harness.rs` | integration tests through the real binary |
| `duned/tests/fixtures/fake_acp.pl` | a fake ACP child that also calls the host tools |

## Testing without a harness

`tests/fixtures/fake_acp.pl` is a real ACP child in ~500 lines of core Perl: it reads
newline-delimited JSON-RPC, answers `initialize`/`session/new`/`session/prompt`, streams
`session/update`, asks for permission, and calls `host_time`, `bot_state`, `fs_read` (including a
traversal attempt) against the token from `session/new`. It is Perl and not Python so the suite runs
in the Rust builder image — `/bin/sh`, `perl`, `rustc`, and no interpreter install step. `JSON::PP`
and `IO::Socket::INET` are core modules, so the fixture needs no packages and no network. The integration test puts an executable
`opencode` shim on `PATH` that execs it, so the *real binary* runs a *real turn* with no harness
installed. The test against a real `opencode` is skipped unless one is on `PATH`.

```bash
docker run --rm -v "$PWD":/repo -w /repo/duned \
  -e CARGO_TARGET_DIR=/tmp/target -e CARGO_PROFILE_DEV_DEBUG=0 \
  rust:1-slim sh -c 'cargo test'
```

## The turn pipeline (HTTP surface)

The gateway above is reachable without a CLI: `duned serve` runs the same turn for any bot that
carries a binding, on the same routes the apps already call.

```
POST /v1/bots/BOTID/messages {"text": …}
  │ 422 bad text · 409 disabled · 409 turn_running (one turn per bot)
  ├─ no binding.json → 404 no such bot (there is no engine to hand the turn to)
  └─ binding.json    → 200 {bot, turn_id, session_id:"harness-BOTID", status:"accepted"}
      binding::load → model merged into the driver's config
      user row persisted · assistant row opened (id known while deltas stream)
      harness::run_turn_with — persona prepended, context injected when the session is new
      assistant row closed · message.done | error
      bot released → the next send respawns
```

* `POST /v1/bots/{bot}/messages` — send. The body is the `prompt.submit` shape the apps already
  send (`text`, optional `session_id`); the reply names what to watch.
* `GET /v1/bots/{bot}/messages?before=&limit=` — the transcript, paged. Same three names a
  `session.history` reply carries (`messages`, `cursor`, `total`); `cursor` is the oldest id on
  the page, `null` at the beginning.
* `POST /v1/bots/{bot}/stop` — Stop, addressed to the **bot**. It ends whatever this bot is running:
  `session/cancel`, the cancel flag, then SIGTERM the harness's whole process group, five seconds,
  SIGKILL — confirmed gone before the reply. No turn id, so a stale or absent `message.start` cannot
  make the button a no-op; nothing running is `200 {stopped: false, reason, message}`, never a 404.
* `POST /v1/bots/{bot}/messages/{turn_id}/cancel` — the original stop route, kept for clients in the
  field. Same ladder and same `stopped`/`reason` body; a turn id that does not match the running turn
  is still `409`, but an idle bot answers `200 {cancelled: false}`, not the old 404.
* `POST /v1/bots/{bot}/messages/{turn_id}/steer` — the owner's words while a turn is running. A
  driver that queues a second prompt takes them **mid-turn** (`202 {steered: true}`); every other
  driver keeps them on the **host's queue** (`202 {steered: false, queued: true, position: n}`), as a
  `user` row at once, fired as the next turn in the same conversation when this one ends. `429
  queue_full` past the bound, and `501 steer_unsupported` only for a slot with no app behind it (a
  routine's, a room's or a compaction's turn). See [Mid-turn messages](#mid-turn-messages-steer-or-queue).
* The conversation's own verbs — reset, rename/hide, archive, list the archive, compact — and the bot's
  instructions (persona + named documents) are listed, with what each does to history and to context,
  in [`CONVERSATIONS.md`](CONVERSATIONS.md).
* `GET /v1/bots/{bot}/events` — the turn stream, **server-sent events**, one `event:` name per
  contract line:

| `event:` | when | payload fields |
|---|---|---|
| `message.start` | the turn was claimed | `bot`, `turn_id` |
| `message.delta` | every `agent_message_chunk` — the answer, and only the answer | `bot`, `turn_id`, `session_id`, `text` |
| `message.thought` | every `agent_thought_chunk` — the model's reasoning, never the answer | `bot`, `turn_id`, `session_id`, `text` |
| `tool.update` | every `tool_call` / `tool_call_update` | `bot`, `turn_id`, `tool_call_id`, `title`, `kind`, `status` |
| `approval` | every permission request (auto-answered with the narrowest allow) | `bot`, `turn_id`, `tool_call_id`, `title`, `kind`, `decision` |
| `cancel` | the switch was pulled | `bot`, `turn_id`, `reason` |
| `turn.heartbeat` | every 15 s while a turn is running (`DUNE_TURN_HEARTBEAT_SECS` overrides) | `bot`, `turn_id`, `elapsed` (seconds), `last` (last event kind) |
| `message.done` | the turn ended | `bot`, `turn_id`, `session_id`, `message_id` (the last row this turn answered in), `text` (its last segment), `segments`, `stop_reason`, `usage` |
| `error` | the turn failed (including `harness_no_reply`: it ended without an answer) | `bot`, `turn_id`, `code`, `message` |
| `turn.idle` | the bot is free again | `bot`, `turn_id` |

Events are published while a subscriber is attached; the transcript is the durable copy, so a
stream attached late re-reads `GET …/messages`.

## Mid-turn messages: steer, or queue

ACP v1 has **no** steering notification: `session/prompt` is one request and its reply ends the turn.
The only mid-turn channel is a **second** `session/prompt` on the live session, which a driver may
queue or replace instead of refusing — a property of the CLI, not of the protocol, so it is a column
in the driver table (`drivers::Capabilities::session_steer`) and only a driver that has been *seen*
to take one claims it.

That column used to decide whether the owner could say anything mid-turn at all: a driver without it
answered `501` and the words went nowhere. It now decides only **where the words go** — into the
running turn, or onto the host's queue — because "this CLI refuses a second prompt" is not a reason to
refuse the owner. Every driver answers; none refuses for want of a steering primitive.

| Driver | `session_steer` | What `POST …/steer` answers | Where the words go |
|---|---|---|---|
| `omp` | `true` | `202 {steered: true, text, at}` | a second `session/prompt` on the live session and a `user` row at the point they were sent; the answer open at that moment is closed and a fresh segment opened after it. omp **replaces** the in-flight prompt: it answers that one `stopReason: cancelled` and answers the correction separately, so the host adopts the correction's own reply as the rest of the turn rather than reporting a cancel the owner never asked for |
| `opencode` | `false` | `202 {steered: false, queued: true, position: n, text, at}` | the host's queue: a `user` row at once, marked `queued` by `GET …/messages` until it fires |
| `codex` | `false` | `202 {steered: false, queued: true, position: n, text, at}` | the same queue as `opencode` |
| `dsh` | `false` | `202 {steered: false, queued: true, position: n, text, at}` | the same queue as `opencode` — its ACP profile permits one in-flight prompt per session, so the **CLI** refuses a second; the host does not refuse the owner |

The queue is **one per conversation**, in the order the owner sent the messages, and it is drained at
the end of the turn that was running — answered, failed or cancelled, all three alike. The message
becomes the next turn in the same conversation: a fresh `message.start`, its row restamped to that
turn so the transcript reads "message, then the answer to it", and an answer of its own. `MAX_QUEUED`
(8) is the bound; past it the route answers `429 queue_full` with a sentence naming the bound and the
position the message would have taken — a refusal the owner can act on, not a message that looks sent.

What the queue is **not**: persisted. Like the running turn itself it is live state in the daemon, so
a restart loses a message that was waiting; its row stays in the transcript, unanswered, and nothing
pretends otherwise. Nor does it apply to a slot with no app behind it — a routine's turn, a room turn
and a compaction are not queueable, because nothing would ever fire the queue or draw it, so a
correction aimed at one still gets the `501` sentence.

The wire is additive, deliberately. `steered` keeps its old meaning (`true` = the words are in the
running turn), so a client that has never heard of `queued` gets a `202` it already knows how to show,
the owner's row in the transcript at `at`, and no new event name. `queued` and `position` exist for a
client that wants to draw "waiting behind this answer"; the transcript route's `queued` field on a row
is the same fact, read from the same live queue, so the mark disappears exactly when the message fires.

### A turn that ends badly still says so

A stall, a ceiling/timeout, a cancel and a harness error all finish the assistant row the turn opened
with whatever text it had, then a single one-line reason: what ended it, how long the turn ran, and the
last event kind the harness was seen producing. The line is capped at 140 characters so it fits a pane.
No bad ending withdraws the row or leaves the transcript empty, and no ending writes a second empty
bubble: there is exactly one row, and the reason rides after the partial answer when there is one.
`turn.heartbeat` is the other half of that promise — a client never has to guess whether a quiet turn
is working or gone, and the heartbeat stops the moment the turn ends and the slot is released.

### What a turn cost

The `usage` on `message.done` is what the driver said the model cost, or `null` when it said nothing:

```json
"usage": {
  "input_tokens": 812,
  "output_tokens": 240,
  "total_tokens": 1052,
  "cost_usd": 0.0021,
  "model": "opencode-go/deepseek-v4.1-flash",
  "source": "acp",
  "session_total_tokens": 18234,
  "session_total_cost_usd": 0.031,
  "session_turns": 12,
  "context_used": 812,
  "context_max": 1048576
}
```

Two different questions live in that block, and the field names keep them apart.

**`input_tokens` / `output_tokens` / `total_tokens` / `session_*` are spend.** They are what the turn
was billed for and what the conversation has been billed for over its whole life.

**`context_used` / `context_max` are occupancy** — the composer's row, and it means the context of the
request in flight, from the agent's `usage_update` when it sends one, else the prompt size — never
the session total. In order:

1. A `session/update` with `sessionUpdate: "usage_update"` carries the agent's own `used` and `size`
   for the request it just built (the dialects that spell them `usedTokens` / `sizeTokens` are read
   too). The **last** one seen during the turn is recorded on the outcome and becomes
   `context_used` / `context_max`. A usage update is a measurement, not an answer: it is classified
   `Usage`, it never carries `text`, and it never reaches the transcript or the reply.
2. With no usage update, `context_used` is `input_tokens` **alone** — the prompt the agent was
   handed. It is never `input + output`: the answer is the generation, not the context. That sum is
   what made a 149k request print as `263k/1M`, and it is the bug this field order fixes.
3. `context_max` is the usage update's `size` when there is one, else the model's own context window
   from the driver's registry, else `null` — and the row then prints the count with no denominator
   rather than a made-up one.
4. **A figure larger than the window it names is a running total, not an occupancy.** Some drivers
   report the session's spend in `used` — opencode's adapter sums every token counter of the last
   message, cache reads included — and a live host drew `9.5M/1M` from it. `used > size` cannot be
   an occupancy, so `harness::GaugeWatch` keeps the last figure per session and the newest request is
   the **difference** from it; the first report of a session has nothing to subtract from and is
   dropped (the row falls back to the prompt size). Nothing on the path adds two turns together.

The row the apps draw is `used/window` (`SessionLine.context(used:limit:)`, `123k/1M`); the spend
stays in its tooltip. The apps read that pair from the turn's own frame (`context_used` /
`context_max`), and the frame's `session_total_tokens` only ever updates the spend — a client that
wrote the running total into the gauge read `over 1M` after every turn. A number that genuinely exceeds the window is drawn **at limit** with the word
`over` (`over 1M`) on the page and the apps, and `AppModel.contextFraction` clamps at `1`: an
impossible pair teaches the reader to distrust the row, and the exact figure is still spelled out in
the tooltip and the accessibility label. `GET /v1/bots/{bot}/usage` answers the same gauge as
`context: {used, window}` from the newest stored turn's `input_tokens` (`usage::gauge_for`, the one
place both numbers are read, which the web page calls too), which is what a reader that arrives
between turns sees.

* The numbers come from ACP's `PromptResponse.usage`, normalised (`inputTokens` / `input_tokens` /
  `promptTokens` are all accepted) in `harness::usage_from_reply`. Nothing is estimated: a driver that
  reports nothing produces `null`, and no row is written.
* `session_*` is the conversation's running total **including this turn**, read from the same
  `turn_usage` rows the routes serve. A client that adds the turn to the total counts it twice.
* The row is written before the frame is published, so a reader that missed the frame and asks
  `GET /v1/bots/{bot}/usage` a millisecond later already sees it. That route answers
  `{bot, conversation_id, conversation, total, last}`, and `GET /v1/usage` answers
  `{host, bots, count}`.
* `cost_usd` is the driver's own figure. There is no price table in the daemon — a made-up price is the
  one number nobody can check.

### Where each `session/update` goes

Every `session/update` the ACP driver sends is classified by its own `sessionUpdate`
discriminator — never by whether it happens to carry a `content` block with text — and only
`agent_message_chunk` becomes the reply. `agent_message_chunk` (the assistant's own words) is
accumulated into the turn's assistant row and streamed as `message.delta`; `agent_thought_chunk`
(and its v2 whole-message form `agent_thought`) is the model's reasoning: it streams as
`message.thought`, is never accumulated, and so never reaches `message.done`, the stored
transcript or the roster preview — the apps fold it under the reply as `.thinkingDelta`, the same
destination the relay's `reasoning.delta` has. `tool_call` and `tool_call_update` (ACP has no
separate result variant; the result travels on the update that follows the call) become
`tool.update`. `plan` is the agent's own task list: it stays on the internal `update` event and no
app draws it. `usage_update` is the agent's own context gauge — `used` of `size` for the request it
just built — and it is classified `Usage`: it stays on `update`, the last one seen during the turn
becomes the outcome's `context`, and it carries no `text` because a token count is not a sentence the
bot said. Anything else — `user_message_chunk`, a later schema's variants, an agent's own
extension — is `Other`: reported on `update` for a reader that knows it, never published as an
answer. ACP has no `error` session update at all: a failed turn is a JSON-RPC error reply or a
closed child, which is the `error` event. A turn that ends having sent no `agent_message_chunk`
has no answer to report, so it ends as `error` (`harness_no_reply`) with the empty assistant row
withdrawn, rather than writing a blank bubble.

### Progress notes ride inside the turn

**The turn boundary is `stopReason`, not a message.** Text the agent emits while it works
(`agent_message_chunk`) streams into the *same* assistant message, and every delta is the reply in
progress. The agent can keep working without ending its turn, but should not narrate routine steps.
Progress updates are reserved for genuinely long work and meaningful findings, changes of plan,
blockers, or completion; quick requests should skip the preamble.

The host still guards against a bot ending a turn on a promise to do work, but the guidance now keeps
updates concise so the transcript is not cluttered with a play-by-play. The continuation guard is
separate from the progress style:

* the fleet rules' "Keep progress useful" bullet (`prompt::fleet::REPORTING_RULE`), the one block
  every bot is given, whatever its soul says;
* the `progress-notes` bundled skill, installed for every bot like `file-share`;
* `prompt::TURN_RULE`, the host's own line prepended to the owner's text for drivers that cannot
  accept a system prompt.

**The fleet rules are stated once, not seventeen times.** `duned/src/prompt/` is the whole shared
policy as named constants (`fleet::CARDS_RULE`, `SECRETS_RULE`, `INITIATIVE_RULE`, `HONESTY_RULE`,
`DELEGATION_RULE`, `FILES_RULE`, `TIME_RULE`, …) and one assembler,
`prompt::build_system_prompt(profile, platform, tz, harness)`. Its order is fixed: identity, fleet
rules, response format, platform and tool notes, the bot's role (soul), owner documents, memory, the
user portrait. `prompt::PRECEDENCE_RULE` sits between the platform notes and the role: a soul or a
document may add tone and facts, and may never relax cards, approvals, secrets, honesty or the reply
shape. `instructions::context_block` reads the files and hands them to the builder; a profile's soul
keeps only its role and personality, and a new bot cannot be born without the rules. The cards rule
is the owner's own wording and is what makes every bot surface behave the same.

**The owner's timezone arrives with the message, not from the host's clock.**
`POST /v1/bots/{bot}/messages` accepts an optional `timezone` field (the device's IANA zone, e.g.
`Europe/Berlin`); `prompt::client_timezone` resolves it against the host's timezone database and the
prompt carries one line, `Owner's local time: Europe/Berlin.` An absent or unknown zone is never
guessed: the line says it was not supplied and the bot states times as "local time" and asks once. A
queued send carries its own zone — and its platform — to the turn that finally answers it.

**A reply is read in a chat bubble.** The fleet block asks for a direct, compact default: one or two
sentences for a simple question, or a result sentence and up to three short bullets for completed or
complex work. It tells bots to omit repeated context, routine narration, and generic closing offers
while retaining details and caveats needed to act safely. The host also keeps the agent's own
paragraphs apart. A turn accumulates every
`agent_message_chunk` into one assistant row, and an agent that narrates while it works sends one
assistant message per paragraph; a change of `messageId` is therefore a real boundary and becomes a
blank line. Without it, separate paragraphs were glued together (`…the brief.Scrape finished…`),
making longer replies harder to scan on a phone.

**The continuation guard.** The host does not rely on wording alone. When a turn ends cleanly
(`stopReason: end_turn`, no error, no Stop, no permission request) and its final lines still promise
work — `I'll now`, `Next, I will`, `Let me`, `I'm going to`, `Next step`, `then I'll` — with no
completed-work claim (`done`, `finished`, `here is`, `all set`…), the host sends **one** continuation
prompt inside the same turn budget:

```
Continue: finish the task you were doing. Do not report progress as a separate reply.
```

The continuation is the same turn: same `turn_id`, same assistant row, same `message.done`, and its
tokens are summed into that turn's usage. Each one writes an audit record `turn_auto_continued` with
the bot (`profile`), which attempt it was, and the promise that fired — the reply's text is never
recorded. It never fires on a cancelled turn, an error, `max_tokens`, a question to the owner, a
permission request, or a reply that already claims completion.

* **Cap:** 2 continuations per turn by default; `DUNE_AUTO_CONTINUE_MAX` changes it (`0` disables,
  values above 4 are clamped to 4 so a typo cannot buy a model loop).
* **Per bot:** `"auto_continue": false` in `harness/binding.json` (or `PATCH /v1/bots/{bot}` with
  `{"auto_continue": false}`) switches the guard off for that bot only. Absent means on.

### The transcript is the daemon's

The harness child holds no database. Every row — the user's words, the assistant's own words — is
written to `bridge.db` (`harness_messages`), and **history, paging, the bot list's previews and
the unread counts read that table**. A conversation therefore survives a driver change and is never
anything but this store's. A bot with no binding is not a bot this host has: its routes answer
`404 no such bot`.

### Session continuity, and the persona

* The driver advertises `loadSession` → the last turn's ACP session id is stored per bot and
  offered to `session/load`; the agent's reply decides, and a refused load falls back to a fresh
  session rather than losing the turn. The transcript session is then the agent's own id.
* **A load's replay is history, not output.** `session/load` streams the whole conversation as
  `session/update` frames and only then answers (ACP session-setup), so those frames are dropped
  once the reply arrives — the transcript already holds them, and letting them through made the
  new turn's answer begin with an old message.
* It does not (opencode today) → every turn is a new child and a new session, so the transcript is
  grouped under one stable id per bot (`harness-<bot>`), and the newest 20 rows are injected ahead
  of the user's text as labelled context. The choice is visible in the stream: the internal
  `session` event carries `resumed: true|false`, `contextChars`, and `instructionsChars` on the turn that delivered the standing block.
* The persona travels in the prompt (prepended — `systemPrompt` is not advertised, see the driver
  table) and so does the context. Neither is ever written as a transcript row: a row holds either
  the user's actual words or the assistant's actual words, so the conversation the apps draw never
  shows a fake user message carrying instructions.
* **History and standing instructions are not the same thing, and each is delivered once.** A
  reused session already holds the conversation, so the transcript rows and the compacted summary are
  not injected into it — and the owner's named documents (`instructions::context_block`) are
  *instructions*, which a session reads once: a new session gets the block with its first prompt, and
  a later turn sends it again only when a document changed (a different hash) or after twelve turns
  without one (`prompt_delivery`, the re-anchor for an agent that compacted its own history). Before
  0.11.30 the block rode every turn, which meant a live session accumulated one 10–15k-character copy
  per turn, the provider re-read all of them, and the changing prefix kept the prompt cache cold —
  one conversation reached 303,853 input tokens for a single turn. `TurnContext` still carries the two
  separately (`instructions` and `context`), and the `session` event names `instructionsChars` on the
  turn that delivered it, so "the documents reached this session" is visible rather than assumed.

### The warm pool, and pre-warming the first message

A turn leaves its child **and its live ACP session** parked (`harness/warm.rs`), keyed by bot, for
`DUNE_HARNESS_WARM_IDLE` seconds (default **900** — fifteen minutes; `0` disables pooling). The next
message to that bot prompts the same session, with the same MCP host and bearer, instead of spawning
a process, `initialize`-ing it and opening a session — so only that message's own words travel, and
the provider's prompt cache is still warm.

The window is fifteen minutes because that is what a *person* does, not what a script does. At the
old 60 s default a live host was cold on **every** turn of a real conversation, two minutes apart:
`child=cold session_reuse=false spawn_ms=1 initialize_ms=1304 session_new_ms=2547` on each one, i.e.
the pool existed and never once applied. The cost it was failing to remove is the whole cold
opening, measured on `dunebot:full-0.11.6` against opencode 2.4.3:

| stage | what it is | measured |
|---|---|---|
| `spawn_ms` | forking `opencode acp` | 1–6 ms |
| `initialize_ms` | the agent's own boot (`cli starting` → ACP server up) | 1.1–5.2 s |
| `session_new_ms` | `session/new`, which includes the agent's MCP handshake with our loopback host | 2.4–9.9 s |
| `to_prompt_ms` | all of the above concatenated: the host's cost before the model has anything | **3.5–15 s** |
| `first_token_ms` | the model's own time to its first frame | 1.5–5.5 s (and up to 36 s of silent reasoning) |

`DUNE_HARNESS_WARM_MAX` (default 4) caps how many children are parked at once; a full pool closes
the child parked longest ago, so the bot somebody is talking to is never the one evicted. Four
`opencode` processes measured ~90 MB resident each.

A parked session that has expired is not a failure: a turn refused before it says a word is retried
once, cold, and only the daemon's log names the retry.

The remaining slow message was therefore the *first* one after an idle window, and it was slow only
because nothing had opened the session yet. `POST /v1/bots/{bot}/prewarm` does exactly what a turn's
opening does and nothing else — bind, spawn, `initialize`, `session/new` with the MCP server and the
persona, park the pair — with no prompt, no transcript row and no model call, so it costs a process
and one round trip, never tokens. It answers the stage timings it already has (`spawnMs`,
`initializeMs`, `sessionNewMs`, `totalMs`) and whether it was needed: `status` is `warmed`,
`already_warm` (a child is parked), `recently_warmed` (an attempt started inside
`prewarm::RETRY_WINDOW`, ten seconds — a storm guard, deliberately *not* the idle window, so a bot
whose child was swept or evicted can be warmed again seconds later) or `disabled` (pooling off). It
is behind the same device gate as every other `/v1` route, refuses `409 turn_running` rather than
queueing behind a turn, and answers `504` under `harness::prewarm::ceiling()` instead of hanging.

Three things call it, all fire-and-forget and all logged rather than surfaced: the apps when a
conversation is opened and when the app returns to the foreground with a bot selected; the web
app's conversation page beside the render; and **the host itself** on the two routes that mean "this
conversation is on screen" — `GET /v1/bots/{bot}/events` (the app's stream dial) and
`GET /v1/bots/{bot}/messages` (the transcript read). The dial is the important one: it happens
seconds before the owner has typed anything, which is the only moment a child can be opened for
free.

A turn that arrives while a pre-warm is still opening its bot **waits for it** (up to 5 s) instead
of racing it with a second child: the apps dial and then send, so this is the common case, and two
children for one bot would be worse than either. Measured on a live container: the first message of
a conversation now starts at the prompt — **12.65 s → 2.4 s**, and a second message **2.1 s**, of
which 0 ms is the host's.

### What a turn tells the app while it waits

`message.start` is published within ~30 ms of the send, and the wait that follows used to be silent
— 4.8 s on a good turn, 41 s on a reasoning one, indistinguishable from a broken app. The harness
now publishes `turn.stage` frames, one per fact it actually knows:

| stage | meaning |
|---|---|
| `queued` | the turn is claimed. `child: "warm"` (a parked child answered it, so the prompt is next) or `child: "cold"` (one is being opened: expect seconds) |
| `sent` | the `session/prompt` frame went to the agent. Everything from here is the model |
| `thinking` | the agent has begun producing something — a thought, a tool call, a word. Said once |

A composer maps `queued` → "starting", `sent` → "waiting for the model", `thinking` → "thinking…",
and never has to invent a spinner that might be lying about a dead turn. The matching number is on
the daemon's log line: `to_prompt_ms` is the host's own cost, and
`first_token_ms - to_prompt_ms` is the provider's.

The pre-warm itself is not free, it is only off the path: measured on the container built from
`feat/prewarm` (opencode 2.4.3), it costs 4.3–6.6 s (spawn 0–2 ms, `initialize` 1.0–1.4 s,
`session/new` 2.5–5.3 s), and the turn that follows reports `spawn_ms=0 initialize_ms=0
session_new_ms=0` with `prompt_bytes` down from the context-carrying 173 to the message's own 50.


### Controls and failure modes

* **One turn per bot, and a second send joins it.** The running table owns the bot's single turn;
  a send while it answers is handed to the live session where the driver steers, or queued behind
  the turn (`202`) where it does not. There is no busy refusal; the only refusal left is the queue's
  bound — past `MAX_QUEUED` (8) waiting messages a send answers `429 queue_full` with the position it
  would have taken.
* **A silence clock, not a length.** `DUNE_HARNESS_TURN_TIMEOUT` (600 s) is how long the agent may
  go **without a single update** before the host sends `session/cancel`; every `session/update`
  restarts it, so a build, a routine or a research pass that keeps reporting itself runs as long as
  it needs. `session/prompt` is sent with no clock of its own, because a number chosen for chat
  replies cannot tell a working turn from a wedged one.
* **A whole-turn backstop.** `DUNE_HARNESS_TURN_CEILING` (21600 s, six hours) ends a turn that
  never stops talking, and says so: `turn_ceiling`, "reached its 21600-second whole-turn ceiling".
  It is wall time, never restarted by activity, and it runs the cancel ladder so the turn's
  background work dies with its process group. Six hours, because a release pass — fix, build, CI,
  publish, verify — is a longer turn than a single build, and an hour cut two of them off.
* **A child that dies mid-turn** surfaces `error` (`harness_closed`), keeps whatever partial text
  it streamed, marks the bot idle, and the next send spawns a fresh child. The integration test
  (`tests/harness_turn.rs`) drives all of this against the fake ACP child.
* `GET /v1/bots/{bot}/turn` reports `running` and the turn id — the heartbeat a client can poll
  instead of holding the stream.

## How the apps receive turns

Both the Mac app and the iOS app can now be served by the daemon's HTTP turn path. The client is
`Sources/DuneKit/BotEventsClient.swift` (Foundation only, no package): a `URLSession` byte stream
in, a `POST` out, an answer back.

### One bot, one path

A bot's turns come from one place: its binding. `GET /v1/bots/{bot}/turn` answers `200` with the
turn registry for a bot that carries `harness/binding.json` and `404` for one that does not, so the
app can tell "this bot is idle" from "this host does not have this bot" without guessing.

The prompt goes to `POST /v1/bots/{bot}/messages`, and its reply and cards arrive on
`GET /v1/bots/{bot}/events`.

The rule is enforced in code, not by convention. `AppModel.apply(_:from:)` drops any frame that
shapes a turn — delta, completion, tool card, context, server request, withdrawal, error — when its
origin is not the bot's route, *before* the transcript or the pending-request store sees it. A reply
therefore cannot be drawn twice, and a `message.done` from the path that did not run cannot close a
turn the other path is still writing. Transport frames (`ready`, `state`) and row decorations
(`session.updated`, `reaction.updated`) pass either way: they belong to no turn.

### The stream

`BotEventsClient.start(bot:session:)` subscribes with the same device bearer every other bridge call
mints (one ticket per request, a fresh one per reconnect). Frames are parsed by `SSEFrameParser`
(LF/CRLF lines, `:`-comments from `KeepAlive`, multi-line `data:`, and a chunk boundary inside a
UTF-8 character are all handled) and decoded by `BotEventDecoder` into the `ClientEvent` values the
apps already apply — no second vocabulary, no second set of switches:

| `event:` | becomes | drawn as |
|---|---|---|
| `message.start` | (nothing) | records the turn id the answers are posted under |
| `message.delta` | `.messageDelta` | appended to the in-flight assistant bubble |
| `message.done` | `.messageComplete` | finalises the bubble, writes the row, ends the turn |
| `tool.update` | `.toolStart` / `.toolComplete` | the tool cards, by `status` |
| `server_request` | `.request(ServerRequest)` | the approval / clarify / secure-entry card that method draws |
| `request.cancel` | `.requestCancelled` | the card is **dismissed** — a withdrawal is not a deny |
| `error` | `.error` **then** `.messageComplete` | the reason, then the partial text is kept as a row and the turn is finished |
| `turn.idle` | (nothing) — but it **finishes** a bubble this client saw start | the turn is over; the transcript is the durable copy. This is also the frame that clears a client's working state, and the ring's terminal state below is what a reconnect past it is owed |

The stream is attributed to the conversation the app has open for the bot (`start(bot:session:)`),
because the pane is keyed by the id its `session.resume` returned while the daemon writes
`harness-<bot>`. A reconnect re-dials with exponential backoff (0.5 s doubling, capped at 30 s,
`BotEventsBackoff`), honouring a `retry:` hint when the daemon sends one and replaying the last
`id:` as `Last-Event-ID`.

### A late subscriber is served, not dropped

Every frame is numbered (`id: N`, per bot, monotonic from 1) and every bot keeps a ring of its last
256 frames / 1 MiB (`harness_turn::EVENT_RING_FRAMES`, `EVENT_RING_BYTES`). On connect the route
subscribes **first** and snapshots **second**, then replays, dropping the overlap by id:

| the client's `Last-Event-ID` | what it is sent |
|---|---|
| `N` | every buffered frame with id > N, then the live ones |
| none, a turn is running | that turn from its `message.start`, then the live ones |
| none, the bot is idle | live frames only — a finished turn is the transcript's job |

When the requested range has already rolled out of the ring the stream says so with a
`replay.gap` frame (`{bot, from, oldest, detail}`) and still replays what it has: a short turn that
names its own gap, never a turn that silently starts mid-sentence. The transcript
(`GET …/messages`) remains the durable copy for anything older than the ring.

**The last terminal state outlives the ring.** Each bot also keeps the turn id and end time of its
most recent `turn.idle` outside the 256-frame window (cleared by the next `message.start`). When a
reconnecting client would have hit `replay.gap` and that terminal frame had rolled out, the stream
re-issues it as the newest frame (a fresh id, so the client's `Last-Event-ID` advances) — after the
gap frame and the buffered frames. A client that was backgrounded across the end of a turn is
therefore told it is over rather than left holding a thinking badge. A live bot is never told this:
its new `message.start` cleared the stored terminal state.

`GET /v1/bots` carries both facts separately: `live` is the warm harness session being loaded (true
across an idle gap) and `answering` is a turn in flight right now. A badge drawn from `live` shows
"thinking" long after the answer landed; `answering` is the field a turn indicator reads.

An idle stream carries a `:` comment every 10 s (`DUNE_EVENTS_HEARTBEAT` overrides it for tests), so
a client can tell *quiet* from *dead* without re-dialling and a proxy cannot time it out. The app
re-dials only when the comments stop for 30 s (`BotEventsClient.heartbeatTimeout`); a 20-second
quiet turn is normal and is never re-dialled.

### One stream, opened before the send

`AppModel.submitTurn` awaits `BotEventsClient.ensureStream` — the stream **open**, not merely
requested — before it POSTs. One stream per bot is kept alive while the bot is selected; a turn does
not open, close or re-dial it. With the ring above, a stream that opens late is no longer fatal, but
a stream that is open first is a turn that never needs replaying.

Both sides log one line per turn so a slow turn can be attributed rather than guessed at:

```
duned turn bot=aria driver=opencode child=warm session_reuse=true spawn_ms=0 initialize_ms=0   session_new_ms=0 prompt_bytes=64 first_token_ms=1180 first_text_ms=1195 total_ms=2400 stop=end_turn
turn stage bot=aria stream_open_ms=0 post_ms=18 first_delta_ms=1213
```

### The warm child and the live session

A bot's ACP process — and the session open in it — is kept for `DUNE_HARNESS_WARM_IDLE` seconds
(default 60, `0` disables pooling) after a turn. The next message to that bot prompts the **live
session** on the same child: no spawn, no `initialize`, no `session/new`, and no re-sent context, so
the provider's prompt cache survives. The session's MCP entry is the host and bearer it was created
with (ACP has no "update the tools" call), so that host keeps serving and its token is *renewed* per
turn with that turn's grant rather than re-minted.

A session is only reused inside the conversation that opened it: a `/conversation/reset` starts a
new conversation id, so the old session is not offered. A turn that failed, was cancelled, or whose
child closed parks nothing, and the next send spawns fresh. The child is keyed by bot and checked
against the driver — one bot's process can never answer another bot's turn.

### Answering a request

`server_request` carries the exact JSON-RPC frame the app renders for a turn
(`{jsonrpc, id, method, params}`), so the card is the one that already existed. The answer goes to

```
POST /v1/bots/{bot}/messages/{turn_id}/answer
{"id": "srq-9f2c1a4b77e0", "result": {"choice": "once"}}
```

with `result` the shape the app already sends (`{"choice": …}` or `{"answers": {…}}`). The
`{turn_id}` is the one `message.start` announced for the bot — never a stored id, never the reply to
the send — and `BotEventsClient.answer` refuses to post at all when no start frame has been seen
(`BotEventsError.noTurn`).

`200` clears the pending row. `409 request_not_waiting` means the card is stale — answered on the
other device, withdrawn after its ask timeout, or never this turn's — so the row is cleared and the
composer says **"that request is no longer waiting"**; it is not an error, and nothing is sent to
the agent. A real transport failure keeps the card and shows the banner, as before.

### The only transport

Everything above assumes a turn exists. It is the same pipeline for every bot, and the rest of the
app follows it: the host answers its own health, lists its own bindings, serves the stored
transcript and streams the turn over SSE. There is no socket beside the HTTP surface and no second
store to disagree with. What each surface uses:

| Surface | Route |
|---|---|
| Connection | `GET /v1/health` answering `200 {"status":"ok"}`. |
| Bot list | `GET /v1/bots` — one row per binding, carrying `harness`, `model`, `persona`, `last`, `unread`. |
| Which turn route | `GET /v1/bots/{bot}/turn`, primed by the roster and remembered per bot. |
| Open | `GET /v1/bots/{bot}/messages` (the daemon's stored transcript) + `GET /v1/bots/{bot}/events`. |
| Send | `POST /v1/bots/{bot}/messages`. |
| Interrupt | `POST /v1/bots/{bot}/stop` — no turn id: the hub ends whatever this bot is running (`session/cancel`, SIGTERM the process group, 5 s, SIGKILL). `stopped: false` means nothing was running, which is a successful press, not an error. The old `…/messages/{turn_id}/cancel` remains, through the same ladder. |
| Attachments | `POST /v1/bots/{bot}/attachments`, which stores the bytes in the bot's own media folders and answers with the `@image:` / `@file:` reference this module's parser resolves. The prompt then carries the reference. |
| Persona / model | the binding, through the roster. `AppModel.describeBot` composes a `ProfileDescription` from it, and the model chip reads `Bot.model`. |
| Unread + preview | the roster's `last`/`unread`, counted against this device's read marks (`?since=bot:seconds,…`). |
| Paging | `GET /v1/bots/{bot}/messages?before=<id>`. |

**Connection state comes from host health.** `AppModel.start()` asks `GET /v1/health` first, and a
`200 {"status":"ok"}` sets `connection = .connected`; `hostReachable` is the authority from then on,
so a stream that is dialling, backing off or dead never repaints a host that answered as "not
connected". A genuinely unreachable host still says so: health failing is the one thing that can
take the connection back, and `Retry` reconnects.

A third state is its own message rather than a failure: health ok and the roster empty is
**"No bots yet — sign in to an agent runtime under Settings → Agent runtimes, then create your
first bot from the + menu"**, with one **Check again**. The first bot is made in the app, not in the
host's web app: `/app/bots` exists on the daemon but no empty-roster surface in either app links to
it. Every one of these sentences names the paired host (or "this host").

Two routes this client calls are the daemon's own and must be served for the table above to hold —
`GET /v1/bots` and `POST /v1/bots/{bot}/attachments`. A host that answers `404` for them is an older
daemon, and the app says so rather than inventing a bot list.

### What is deliberately not here

Reading a harness bot's transcript is `GET /v1/bots/{bot}/messages`, and the panes call it on open
and for "load earlier" (`before=<id>`). A cold open reads the host's newest page, so the first frame is
the round trip rather than a snapshot from the previous launch. Editing a sent message and minting a
second session do not exist: one endless conversation per bot, archived rather than closed.

## What this slice does not do (yet)

* **`duned harness run` continuity.** The CLI's `run` is still one turn, one session; continuity
  (session/load or injected context) belongs to the HTTP turn pipeline above.
* **A CLI approver.** `duned harness run` has nobody watching, so it attaches no owner: `ask_owner`
  is refused immediately and a permission request gets the narrowest allow the agent offered. The
  surfaces that *can* answer are the HTTP turn route and the browser app (see *Asking the owner*).
* **Audio and embedded resources.** Prompt blocks are text and (when the agent negotiated them)
  images; the client still advertises no filesystem or terminal capability to the agent.
* **Model selection over ACP.** opencode reads it from its config file (merged, see above); `omp` is
  left to its own profile.
* **A real login.** A turn that needs a provider credential cannot be verified without one; `probe`
  needs none, and the fake child proves the plumbing.

## Reaching the owner's other machines

The runtime image carries `openssh-client-default`, `rsync` and `curl`, so a bot asked to look after
a lab machine has the binary to do it. A missing `ssh` made the only possible answer "I cannot",
which was never the rule.

Keys are not in the image. They live on the volume:

```
/data/ssh/id_ed25519     0600, owned by 65532
/data/ssh/known_hosts    optional; a first connection otherwise asks a question a bot cannot answer
```

ssh reads the bot's own `~/.ssh/config` under `/data/bots/<bot>/` if one is written.

**A tailnet address needs tailscaled.** The image does not bundle it: that would make every install a
tailnet node whether or not the owner wanted one. Use the sidecar profile
(`deploy/docker/compose.tailnet.yaml`) and run `duned` in the sidecar's network namespace.
