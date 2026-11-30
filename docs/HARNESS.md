# The harness gateway

`duned` can host a coding-agent CLI directly: spawn it as a supervised child, speak **ACP v1** to it
over stdio, and give it the host's own tools over a **loopback MCP server**. This is the first vertical
slice — one harness (`opencode`) proven end to end — and it is *additive*: the engine path (bots,
sessions, transcripts over a token) is untouched, and no existing subcommand, route or listener
changed.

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
| `session` | after `session/new` | `sessionId`, `bot` |
| `attachments` | when the turn carries attachments, before the prompt is sent | `route` (`image_blocks` or `text_fallback`), `reason` (the sentence the route decision made), `negotiatedImage`, `tableImages`, `items[{name,path,mime,bytes,outcome,reason}]` |
| `update` | every `session/update` | `sessionId`, `kind` (e.g. `agent_message_chunk`), `text` when it is text, `update` (the raw object) |
| `permission` | every `session/request_permission` | `sessionId`, `toolCallId`, `title`, `kind`, `decision` (option id, or `null` = cancelled) |
| `notification` | any other agent notification | `method`, `params` |
| `agent_closed` | the child's stdout closed | `reason` |
| `lagged` | an event subscriber fell behind | `skipped` |
| `turn_done` | the turn ended | `sessionId`, `stopReason`, `updates`, `permissionRequests` |
| `error` | the turn could not run | `code`, `message` — and a non-zero exit |

`stopReason` is the agent's own: `end_turn`, `max_tokens`, `max_turn_requests`, `refusal`, `cancelled`.

**Exit codes.** `0` when the turn (or the probe) succeeded; `1` when it did not — with the reason on
stderr and an `error` line on stdout; `2` for a usage error (a missing `--prompt`, an unknown flag),
which starts nothing. A turn that hits `DUNE_HARNESS_TURN_TIMEOUT` sends `session/cancel`, reports
`harness_timeout` and exits `1`; the child is then SIGTERM'd, given 5 s, and SIGKILL'd.

## The driver table

`duned/src/harness/drivers.rs` holds `DRIVERS: &[Driver]`. Each entry is a `const` struct: id, display
name, program, args, env, default model, capability flags, home strategy, model-config location, notes.

| id | argv | per-bot home | permission requests | loadSession | systemPrompt | model config |
|---|---|---|---|---|---|---|
| `opencode` | `opencode acp` | isolated (`HOME` + `XDG_*` → bot) | yes | no | no | `.config/opencode/opencode.json` → `model` |
| `omp` | `omp acp` | isolated (`HOME` + `XDG_*` → bot) | no (unobserved) | no | no | none (the CLI's own profile) |

**What the flags mean.** ACP v1 makes text prompts, `session/update` streaming and accepting
`mcpServers` on `session/new` mandatory; everything else is optional. The table records what we have
observed. A capability nobody has seen on a given CLI is `false`, because claiming one we have not
seen is how a gateway sends `systemPrompt` to an agent that never advertised it and gets a validation
error instead of a turn. `probe` prints what the agent *actually* negotiates next to the table's claim
(`tableClaims` in `--json`), so the table is corrected from evidence rather than from memory.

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

## Images the model can see

A picture a device attaches is stored **on the host**, and the stored message carries a *reference*
to it — `@image:<path>` on its own line, or a `📎 @file:<path> (mime, size)` line inside the engine's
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

**What is deliberately not done.** No EXIF re-encode: stripping metadata means re-encoding, which
needs an image codec crate — a larger dependency than this whole slice, for a transformation that
risks corrupting a picture we cannot verify afterwards. The original bytes are forwarded, and the
size cap bounds the exposure instead. A document (`@file:` of a PDF, XLSX, …) is never sent as an
image block even on the image route: it is refused with a reason and exposed through `fs_read`.

**The honest limit.** A harness without image support can still *work with* a picture — read its
bytes, decode them, shell out to a converter — but it cannot *see* it: the model's context receives
text about the file, not the pixels. Whether a driver truly accepts blocks is the negotiation's
answer, not an assumption; `duned harness probe <driver>` prints what it negotiated.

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
* `persona` is capped at 32 KiB — it is re-sent with every turn.
* `bot_id` becomes a path segment, so it is validated as one: letters, digits, `-`, `_`, ≤ 64 chars.

**The home is the isolation boundary.** Every harness process for `BOTID` gets
`$DUNE_HOME/bots/BOTID/harness` as `HOME`, plus that driver's XDG variables pointing inside it. Two
bots therefore hold two logins; one bot's process cannot read the other's credentials because its
`HOME` does not point at them, and the MCP file tools are confined to `workspace/` inside that same
directory.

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
| `duned/src/harness/mcp_host.rs` | loopback MCP server, token store, the five tools, path confinement |
| `duned/src/harness/images.rs` | attachments on a turn: reference parsing, caps, refusals, image blocks or the text notice |
| `duned/src/harness/binding.rs` | per-bot binding, per-bot home, model merge |
| `duned/src/harness/mod.rs` | `probe`, `run_turn`, `duned harness …` |
| `duned/tests/harness.rs` | integration tests through the real binary |
| `duned/tests/fixtures/fake_acp.py` | a fake ACP child that also calls the host tools |

## Testing without a harness

`tests/fixtures/fake_acp.py` is a real ACP child in ~200 lines of stdlib Python: it reads
newline-delimited JSON-RPC, answers `initialize`/`session/new`/`session/prompt`, streams
`session/update`, asks for permission, and calls `host_time`, `bot_state`, `fs_read` (including a
traversal attempt) against the token from `session/new`. The integration test puts an executable
`opencode` shim on `PATH` that execs it, so the *real binary* runs a *real turn* with no harness
installed. The test against a real `opencode` is skipped unless one is on `PATH`.

```bash
docker run --rm -v "$PWD":/repo -w /repo/duned \
  -e CARGO_TARGET_DIR=/tmp/target -e CARGO_PROFILE_DEV_DEBUG=0 \
  rust:1-slim sh -c 'apt-get update -qq && apt-get install -y -qq python3 && cargo test'
```

## What this slice does not do (yet)

* **Session continuity.** Every `run` is a new session; `loadSession` is `false` in the table and the
  gateway never calls `session/load`.
* **A UI for permissions.** The CLI auto-answers; the event carries the id a UI would answer with.
* **Audio and embedded resources.** Prompt blocks are text and (when the agent negotiated them)
  images; the client still advertises no filesystem or terminal capability to the agent.
* **Model selection over ACP.** opencode reads it from its config file (merged, see above); `omp` is
  left to its own profile.
* **A real login.** A turn that needs a provider credential cannot be verified without one; `probe`
  needs none, and the fake child proves the plumbing.
