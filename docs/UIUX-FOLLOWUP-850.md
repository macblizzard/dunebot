# Dunebot iOS follow-up — build 851 (after build 850)

**Date:** 28 December 2026  
**Scope:** iOS only (macOS app/UI deliberately deferred by owner)  
**Starting ref:** `0116efc1aefe7976d49493d0d8798b66b60c0687` (build 850, branch `uiux/completion-849`)  
**Tested candidate ref (build 852):** `c647912cd4ab2b771ceb90aa50999560a5e8c673`  
**CI run (build 852):** [`52273267065`](https://github.com/macblizzard/dunebot/actions/runs/52273267065) — **success** after re-running the Swift-packages job cancelled mid-build by pool starvation; iOS-only Debug, version 0.1.852 / build 852

Status language: **FIXED & TESTED** = implementation plus automated tests in this repo (source/fixture level); **IMPLEMENTED — VALIDATION PENDING** = code and guards in place, physical-device evidence still required; **NOT RUN** = no physical iPhone 16 Pro recording; **DEFERRED BY OWNER** = macOS work. No physical-device claim is implied by CI success.

## Per-ticket status

| ID | Status | What changed / evidence |
|---|---|---|
| I01 | FIXED & TESTED (source + Swift fixture; device NOT RUN) | Typed `AppModel.QueueActionKind` / `QueueActionFailure` / `QueueOperationInFlight`; captured `QueueTarget` (host generation, bot epoch, session, visit/navigation epoch, row id). `editQueuedMessage` performs remove-then-hand-over: it never touches the composer until delete is acknowledged, then publishes `queuedEditedText` and the screen adopts it only if the draft is empty or the person confirms replacement. `cancelQueued` removes only the acknowledged row. `sendQueuedNow` coalesces duplicate taps. 409/404/transport ambiguity reconciles through `GET /v1/bots/{bot}/messages`, preserving readable rows and distinguishing still-queued / promoted / gone / failed. Queue failures have their own bar (`queueActionFailureBar`); “Retry removal”, “Try send now again”, “Refresh queue”, “Copy as new message”, Dismiss; the generic `sendErrorBar` Retry is never used for queue failures. Offline/cached queue controls are disabled and labelled `CACHED QUEUE`. Diagnostics log kind/row/bot/status/outcome/elapsed/token without message text. |
| I02 | FIXED & TESTED (source + fixtures; device NOT RUN) | `HostAuthorization` (`unknown`/`authorized`/`authRequired`); public `/v1/health` is reachability only; authenticated readiness requires a successful authenticated host route. `canPerformRemoteActions` centrally gates send/steer, queue operations, reset/rename/archive/hide, interrupt, reactions and approval/request answers. 401/403 stops automatic retries and shows sign-in required; certificate/TLS failures pause automatic retries without weakening TLS. Cache scope is `origin#account:<username>` (or `origin#device:<deviceID>`) — one directory per identity; attachment image store, sent-attachment vault, local preferences, pins, read marks, drafts, categories, context-usage and bot-face caches are scoped/cleared the same way. Legacy unscoped caches are not exposed. Visible connection stays debounced `connecting` until an authenticated route answers. |
| I03 | FIXED & TESTED (source; first-frame device recording NOT RUN) | `CachedBot` now persists `category`; the chat-list cache document carries `BotCategoryState` (definitions/order) in the same atomic snapshot (`DuneCacheStore.storeCategories`). `hydrateLocalRoster` restores bots, previews and categories together before network; legacy/partial cached bots with category names synthesise missing definitions only for those names. Fresh host roster/category truth still supersedes. |
| I04 | IMPLEMENTED — VALIDATION PENDING | Durable disk restore already runs before the host read; added cache-disabled/miss/evicted/corrupt diagnostics, cleared stale `cachedTranscriptSavedAt` on bot switch, never revives cached pending approvals (`pendingRequests = []`), keeps bounded per-chat writes scoped by store+session. Offline reading and local draft remain; uncached chat shows “This conversation isn't available offline” with Retry now/back. Physical cold-launch/airplane-mode recording NOT RUN. |
| I05 | IMPLEMENTED — VALIDATION PENDING | One host-scoped coordinator; burst delays 3/6/12/24s (five attempts including the initial failed start), monotonic 60s burst deadline, cooldown 60/120/240/300s + 0–10% jitter; Retry now cancels cooldown and starts fresh; stop/logout/host switch cancels. Auth refusal and permanent TLS/certificate errors stop automatic retries. Physical multi-cycle recovery NOT RUN. |
| I06 | PARTIAL — transport/status fixes in; host preview needs approval | `WorkingStepReel` now keyed by active call id: a different active call replaces the phrase immediately; dwell only coalesces phrase updates of the same active tool; nil clears at once (build 850/this batch). Status row accessibility speaks its real line; tool events are idempotent; `turnSerial` stops a late `/turn` snapshot overwriting a newer turn. Bot events stream now tracks byte liveness with ContinuousClock, bounds an SSE line at 4 MiB, and the 20s quiet log says “quiet-stream notice only” (turn state is `GET /v1/bots/{bot}/turn`, not inferred). Physical status recording NOT RUN. |
| I07 | FIXED & TESTED (source; device NOT RUN) | Shared `ToolCardLayout` used by premeasurement, rendering and Find; group row height now header + 8 + cards + 8×(n−1) (no trailing gap); headers measured as one line; expanded body measured with same numbered/gutter rules and capped at 280 with scroll. `ChatTableRow` carries `contentHeight`; Find compares that to `ToolCardLayout.runHeight` (not gap+content), waits for the committed row, and discards stale scroll tokens. Collapse anchor is captured before height-table/row mutation. Physical scroll/Find recording NOT RUN. |
| I08 | FIXED & TESTED (Swift fixture; screenshot NOT RUN) | `DuneKit/MarkdownPreview` is one bounded semantic projection used by `AppModel.previewLine` for cached, roster, feed and completed-reply previews: headings/lists/quotes/links/images/tables/emphasis/inline code/fenced code handled; escapes, filenames, math and Unicode preserved; limit applied after extraction. Swift fixtures cover the handover examples. |
| I09 | IMPLEMENTED — VALIDATION PENDING | Cache preference mutations are fenced to the originating store/generation; single-flight cache/harness reads are host-generation scoped; context usage and bot faces are account scoped; cancelled/superseded refreshes log separately from real failures; existing context usage mismatch guard retained (conversation-* vs harness-* left conservative). Settings root avoids board sweeps (existing). Physical Settings/account-switch matrix NOT RUN. |
| I10 | PARTIAL — local gates green; device NOT RUN | Local Python guard suite: **5,181 passed, 10 skipped, 2,149 subtests passed**. Swift parse gate: `SWIFT_PARSE_OK`. Swift package/UI tests and iOS build run in CI `52250932737`. No physical iPhone tests or performance captures are possible from this Linux host. |

## I01 conflict reproduction (synthetic, automated)

`Tests/DuneAppKitTests/QueueActionTests.swift` drives a `ScriptedHost` and a synthetic authoritative transcript page:

1. **409 while still queued** — Edit keeps `model.draft` unchanged, sets no `queuedEditedText`, keeps the queued row, shows “Could not remove that queued message — it is still queued.” with “Retry removal”; Retry calls only `deleteQueuedMessage` on the same row. No send/steer request is made.
2. **409 where row was promoted** — Edit shows “This message is no longer queued.” with `copyText` only (no auto-copy, no retry); reconcile removes the stale queued row; draft untouched.
3. **409 delete where row was already removed** — reconcile shows no failure bar, removes the row, only one delete call.
4. **409 promote while still queued** — shows “Try send now again”; Retry calls only `sendQueuedMessageNow` on the same row; no delete/send.
5. **Reconcile fetch failure** — shows “Could not confirm …” with Refresh queue only; queued row is left readable rather than guessed away.

Host routes exercised by the fixture shape (existing endpoints, no host code changed): `DELETE /v1/bots/{bot}/queue/{row}` and `POST /v1/bots/{bot}/queue/{row}/send-now`. Client now wraps host refusal status/detail as `BotEventsError.hostRefused` so 409/404 are typed.

## Reconnect constants and state transitions (I05)

- Attempts per burst: immediate start attempt (already done by `performStart`) then **3s, 6s, 12s, 24s** probes; hard burst cap **60s** on `ContinuousClock` including probe wait.
- Cooldown after an exhausted burst: **60s, 120s, 240s, 300s (cap)** plus jitter in **0–10%**; repeats while the app/scope is active.
- Manual Retry: cancels cooldown/coordinator, clears `nextReconnectAt`, runs a fresh `start()`; if already starting it joins `startTask`.
- Stops: explicit Disconnect/stop, sign-out, host/account switch, task cancellation; exits on `authRequired` (401/403) or permanent TLS/certificate refusal (`.serverCertificateUntrusted`, `.serverCertificateHasBadDate`, `.serverCertificateNotYetValid`, `.serverCertificateHasUnknownRoot`, `.clientCertificateRejected`, `.clientCertificateRequired`, `.secureConnectionFailed`, `.cancelled`).
- Probe success alone no longer marks connected for actions: `canPerformRemoteActions` still requires `.authorized`; if health succeeds but the authenticated roster cannot be read, connection is failed, writes stay blocked, and the bounded coordinator retries.

## Cache, attachment and preference privacy scope

- Cache root: `Application Support/Dunebot/Cache/hosts/<CacheKey(scope)>`; scope string is `origin#account:<username>` (case preserved) or `origin#device:<deviceID>`, passed into `DuneCacheStore`. Legacy origin/display-name directories are not read for the new scope.
- Chat list default limit: 100 chats; each chat capped at 2,500 messages; writes atomic; corrupt/schema-mismatched files are deleted and treated as a miss; only disabled/reset/evicted caches disappear.
- Attachments: `Caches/attachment-images/<scope>/` for sent picture bytes; sent-attachment vault JSON and memory caches are scoped on `setScope`; memory tiers cleared on host/account switch.
- Preferences scoped by the same identity: categories (also inside cache document), pins, read marks, hidden bots, drafts, bot activity, muted notifications, context usage, bot faces. Pending attachments/cached conversations/memory caches cleared on scope switch.
- Offline reading limitations: only conversations this device cached after an authorized host page read or completed turn (2,500-row ceiling); only attachments whose bytes this device already saved; older uncached pages and remote media are placeholders; no cached approval is restored as live; remote send/steer/queue/reset/rename/reactions/answers are disabled and never queued/replayed.

## Host-side finding requiring separate approval (not modified here)

- File: `duned/src/harness_turn.rs` — cancel outcome formatting appends `Last seen: <last_seen>` even when `last_seen` is the terminal driver marker `turn_done`, producing “Cancelled after 33s. Last seen: turn_done.” in the persisted preview path.
- Evidence: source observation (the formatting branch) + owner screenshot B; exact originating request/state not reproduced against the owner's host.
- Proposed minimal compatible host fix (needs separate deployment approval): when the outcome is Cancel and `last_seen` is a terminal marker, omit the “Last seen” suffix, or state the terminal result explicitly; do not change the persisted event or cancel semantics without host-side tests. No host code was changed or deployed.

## Remaining validation (I10)

- No physical iPhone 16 Pro run was possible from this host: online/offline cold launch recordings, airplane-mode two-cached-chat run, queue 409 recording, live-status and tool disclosure/Find recordings, Markdown preview screenshots, VoiceOver/Reduce Motion/large text and 850-vs-851 performance samples are **NOT RUN**; repeatable steps are the scenarios in the handover.
- macOS app build, macOS UI suite and browser appearance are **DEFERRED BY OWNER** (no macOS steps ran).
- Physical sideloading requires re-signing the unsigned Debug IPA.


## Build 851 artifact (CI verified)

- Workflow run: [`52258751553`](https://github.com/macblizzard/dunebot/actions/runs/52258751553) — conclusion **success** on head `1932cafb8b03e6e2c07fbb6246df23b56161d63e`; jobs passed: Python guard suite, Rust `duned`, Swift packages (build + test), hygiene, dependency scan, pages, and Apps (iOS simulator Debug build, unsigned archive, IPA packaging/upload; macOS steps skipped by `ios_only=true`).
- Artifact: `Dunebot-debug-ipa`, id `18036368547`, size 19,421,789 bytes, not expired.
- IPA file: `Dunebot-debug-1932caf.ipa` — 19,628,013 bytes; Info.plist verified: bundle `dev.dunebot.app.mobile`, `CFBundleShortVersionString` **0.1.851**, `CFBundleVersion` **851**, `MinimumOSVersion` **17.0**; unsigned Debug (requires re-signing for physical sideloading).
- SHA-256: `4c5da1bbfb4348c703eed5141b49718f26765a94facd44cda59ce31e3d8dfb00`.


## Build 852 — composer activation fix after owner validation of 851

**Owner report on 851:** opening a chat showed the restored/cached transcript, but the composer stayed inactive (field disabled, no keyboard).

**Root cause (source-confirmed):** the 851 I02 post-open fence in `endlessSession` checked `navigationIsCurrent(epoch, bot:)` against the epoch captured *before* `openHarnessConversation`. The first successful host read legitimately assigns the conversation's session id, which bumps `navigationEpoch`; the check then failed and `endlessSession` returned `nil`, so `ConversationScreen.sessionID` stayed nil and `Composer(isDisabled: sessionID == nil)` swallowed every tap. The transcript was already on screen, which is why the log looked healthy.

**Fix:** after `openHarnessConversation`, fence on `selectedBotID`, task cancellation and the visit `openGeneration`, adopt the new `navigationEpoch`, then return the opened session id (or the cached session id when the host read failed offline). Also deduped the memory restore attempt per visit, so context usage is not logged/restored twice for the same visit.

**Verification:** automated guard added (`I02ComposerOpenRegression`); full Python suite passed; Swift packages passed; iOS simulator build, unsigned archive and IPA packaging passed; CI run `52273267065` **success** on `c647912cd4ab2b771ceb90aa50999560a5e8c673`. Physical device validation of composer activation remains with the owner.

### Build 852 artifact facts

- Run: [`52273267065`](https://github.com/macblizzard/dunebot/actions/runs/52273267065), iOS-only Debug, conclusion **success**.
- Artifact `Dunebot-debug-ipa`, id `18043152300`, 19,421,663 bytes, not expired.
- IPA `Dunebot-debug-c647912.ipa`, 19,628,935 bytes; Info.plist: bundle `dev.dunebot.app.mobile`, version **0.1.852**, build **852**, minimum iOS **17.0**; unsigned Debug (re-sign for physical sideloading).
- SHA-256 `9701e184af6074413b6c6a6d56052cbdb61573555a846d9645a909808bea8bf3`.
