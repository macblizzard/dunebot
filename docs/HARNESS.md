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
| `update` | every `session/update` | `sessionId`, `kind` (e.g. `agent_message_chunk`), `text` when it is text, `update` (the raw object) |
| `permission` | every `session/request_permission` | `sessionId`, `toolCallId`, `title`, `kind`, `decision` (option id, or `null` = cancelled) |
| `server_request` | every owner question (`ask_owner`, and permissions when an owner is attached) | `id` (`srq-…`), `method` (the card kind), `params` — the exact JSON-RPC frame the apps answer |
| `request.cancel` | an owner request that expired or was withdrawn | `id`, `method`, `reason` — no payload |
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

## Asking the owner

A harness turn can now **stop and ask the person behind the bot**. The tool is `ask_owner`; the
answer comes back through the same server-request contract the apps already render for engine
turns, so no app changed and no parallel contract was invented.

### The tool contract

```
ask_owner {
  kind:    "approval" | "clarify" | "sudo" | "secret" | "vault.code" | "terminal.read"
  prompt:  "the question, in one sentence"
  options: ["staging", "production"]        // optional; a choice, not free text
  detail:  "context the owner needs"        // optional
}
```

`kind` is exactly one of the server-request methods the relay already forwards and both apps
already answer (`relay.rs: SERVER_REQUEST_METHODS`, `GatewayClientActor.answerableServerRequests`).
Anything else is refused with an error that names the list — a seventh kind would be a card no app
can draw.

**It blocks.** The tool call does not return until the owner answers or the wait expires. The
request crosses to the app as the same JSON-RPC frame the engine's requests use — id `srq-<12 hex>`,
`method` = the kind, `params` = `{prompt, command, detail?, choices?, allow_once, allow_permanent}`
(the field names the cards read, with the same array in both `choices` and `options`). On the
turn's own event stream the frame arrives as:

```
{"type":"server_request","id":"srq-9f2c1a4b77e0","method":"approval","params":{…}}
```

A socket layer forwards `id`/`method`/`params` verbatim. The app answers exactly as it answers an
engine request — `{"choice": "once"|"always"|"deny"}` or `{"answers": {field: value}}` — and the
answer is routed back to the waiting call by request id:

| owner said | the harness reads |
|---|---|
| `choice: once` / `always` (approval, clarify choice) | `{ok:true, kind, answer:{choice:…}}` |
| `choice: deny` | `{ok:false, kind, denied:true, answer:{choice:"deny"}}` — a **delivered answer**, not a transport failure |
| `answers: {…}` (clarify text, secret entry) | the same object under `answer` |
| nothing (timed out) | an `isError` result: `the owner did not answer within Ns; the request was withdrawn` |
| withdrawn | an `isError` result: `the request was withdrawn before an answer arrived` |

A timed-out request is withdrawn to the app as `{"type":"request.cancel","id":…,"method":…,
"reason":"timed out after Ns without an answer"}` — the same withdrawal event the engine sends — and
it is **logged without its payload** (a stderr line names the id, kind and timeout; the prompt is
not quoted). The turn stays resumable: the refusal is a tool result the model reads, the pending
entry is removed, and the turn token is untouched.

A **second** ask while one is pending is parked beside the first, not deadlocked and not refused:
both cards appear and either can be answered first. After `MAX_PENDING_ASKS` (8) unanswered asks the
tool fails immediately instead of queueing forever. The wait is `DUNE_HARNESS_ASK_TIMEOUT` seconds
(default 300, capped at 3600) — the same five-minute budget the engine gives a clarify.

A headless run (`duned harness run` with no UI) attaches no owner, so `ask_owner` is **refused
immediately** with `no owner is attached to this turn` rather than surfacing a card nobody can
answer. A UI layer calls `OwnerHub::attach(sink)` on the turn's hub; the sink receives the
`Request`/`Cancelled` events above and routes answers back with `OwnerHub::answer(id, result)`.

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
`reject_*`→`deny`, in the engine's order; no `session` choice, because a harness grant is per-turn
by construction), the request carries the agent's `title`/`kind`/`toolCallId`, and the owner's
answer maps back to **the exact option id the agent offered**. A withdrawn or timed-out card
answers the agent with `cancelled` — a withdrawal is not consent and not a refusal. Without an
attached owner the previous headless behavior stands: the narrowest allow the agent offered is
answered automatically, and the `permission` event still carries the id a UI layer can answer
itself.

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
| `fs_read` | `path`, `max_bytes` 1–1 MiB (default 64 KiB) | `path`, `size`, `bytes_read`, `truncated`, `is_binary`, `text` |
| `shell_exec` | `argv` (1–64 strings, each ≤ 4 KiB), `timeout_ms` ≤ 120 s (default 10 s) | `exit_code`, `stdout`, `stderr`, `truncated{stdout,stderr}`, `timed_out`, `duration_ms` |
| `bot_state` | — | `bot`, `driver`, `model`, `workspace`, `harness_home`, `turn_active` |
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
| `duned/src/harness/mcp_host.rs` | loopback MCP server, token store, the seven tools, path confinement |
| `duned/src/harness/owner.rs` | the owner channel: `ask_owner`'s blocking, queueing, timeout, grants and the secret rule |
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
  The owner machinery itself is in (`owner.rs`): attach a sink to the turn's `OwnerHub` and both
  `ask_owner` and `session/request_permission` become answerable app cards — see *Asking the
  owner*.
* **Images, audio, embedded resources.** Prompt blocks are text only, and the client advertises no
  filesystem or terminal capability to the agent.
* **Model selection over ACP.** opencode reads it from its config file (merged, see above); `omp` is
  left to its own profile.
* **A real login.** A turn that needs a provider credential cannot be verified without one; `probe`
  needs none, and the fake child proves the plumbing.
