# Dunebot — UI/UX completion report (candidate 0.1.849)

Branch: `uiux/completion-849`, starting from `main` at `ffa32030` (build 848).
This pass is a stabilization patch: no redesign, no rewrite of the #109–#124 transcript
performance architecture, and no host deployment.

## Status matrix

| Ticket | Status | What changed / evidence |
|---|---|---|
| G01 identity | Implemented, source tests | `AppEnvironment.hostOrigin` is the canonical paired origin; roster and conversation route invalidation observe it instead of the editable display label; a rename alone no longer clears routes or restarts voice. Rename captures a `RouteIdentity` (origin + bot + session) and `AppModel.renameConversation(_:expecting:session:)` rejects stale callers before and after the host call. Conversation reset and attachment-picker completion validate the same captured identity. Source guards: `Tests/test_uiux_completion_849.py::G01CanonicalIdentity`. |
| G02 mobile Find | Implemented, UI runtime NOT RUN | The selected tool entry expands its run and its own body, and uses the builder's existing premeasured card height (`memberCenterOffset`) with a member-focused scroll in `ChatTranscriptController` after one main-actor yield. A clear (`xmark.circle.fill`) action empties the query and keeps Find open with focus restored. Source guards: `G02MobileFind`. |
| G03 Settings | Implemented, source tests | Storage detail fires `loadCacheState()` on entry; cache loading is single-flight, host-safe (ignores answers for a previous `DuneCacheStore`), and exposes `cacheUsageMeasured` so an unmeasured total renders `—`, not zero. Runtime sign-in row shows a count only after an authoritative board arrived. Guards: `G03SettingsScopedSummaries`, plus existing `test_settings_navigation.py`. |
| G04 Mac UI suite | Workflow expanded; runtime pending CI | CI now selects all 13 `DuneMacConversationUITests` (previously 6): Find vs sidebar, Escape, header/panel Find, message context menu, pinned/unread sidebar, normal launch, window guard. Guard `G04MacUiSuiteCoverage` asserts every suite test is selected. |
| G05 appearance/browser | Code preserved, rendered validation NOT RUN | Existing semantic tokens and contrast contracts kept. No Mac/iPhone/browser screenshots were produced in this Linux environment; see device gates below. No host was changed or deployed. |
| G06 performance/integration | NOT RUN (device measurements); CI requested | No physical iPhone is available here. Baseline 848 vs candidate timings, RSS/CPU/hitch counts and `DUNE_SCROLL_METER` numbers are NOT RUN; see owner checklist. |
| O01 launch login | Implemented, source tests; device repeat NOT RUN | `SecretLookup` separates missing Keychain items from readable-now failures (all non-`errSecItemNotFound` errors are `unavailable`, never a sign-out). `HostStore` opens the saved host provisionally with `credentialRestorePending`, counts it as saved, and retries on launch, foreground, and `UIApplication.protectedDataDidBecomeAvailableNotification`. `AppEnvironment` shows Connecting and starts the session only after the credential resolves. First install, multi-host picker and explicit sign-out paths keep their existing behaviour. Guards: `O01FalseLoginAndCredentialRestore`. |
| O02 iOS glass header | Implemented in source; visual approval NOT RUN | `TranscriptEdgeStandIn` now covers `safeTop + 92` (status bar/Dynamic Island through the floating header and a soft blend below), uses a genuine `UIVisualEffectView` blur masked with a spatial fade, hides the painted wash in normal mode, and switches to a documented solid canvas fallback under Reduce Transparency/Increase Contrast. It remains noninteractive. Requires simulator + physical iPhone scroll stills/recording and owner approval. |
| O03 home pill | Implemented, source test | Order is Provider usage → More → Settings. Guard: `O03HomePillOrder`. |
| O04 mark all read | Implemented, source tests | Removed from the + menu; added as a shared footer action on `WaitingBotsInbox`, wired only by the phone bell drawer with `canMarkAllRead: model.hasAnyUnread`; disabled when nothing is unread; sheet height includes the 44 pt footer. Mac callers pass no callback so Mac behaviour is unchanged. Guards: `O04NotificationsDrawerMarkAllRead`, `test_mark_all_read.py`. |
| O05 fast boot | Implemented in source; measured timings NOT RUN | `LaunchReadiness.Signals.hasLocalShell` lets a verified saved host reveal the shell immediately, skipping the roster/session wait and artificial minimum splash; network state continues in the banner. Guard: `O05FastReadyLaunch` + Swift `LaunchReadinessTests`. Physical p50/p95 timings NOT RUN. |
| O06 edit/resend | Implemented, source tests; device long-press NOT RUN | `ChatRowView` already declared an unreachable Edit action; the host protocol has no in-place message edit. The phone now passes a real callback: eligible own persisted messages open a prefilled editor that states the original stays in the transcript, confirms before replacing an existing draft, validates captured host/bot/session identity, and places the edited text in the composer for a deliberate send. No silent append, no server-history delete, no fabricated edit. Guard: `O06EditAndResend`. |

## Test evidence (this machine)

- Python guard suite: see final run output in the handoff message (all guards, 10 skipped).
- Swift parse gate: all changed Swift files parsed with `swiftc -parse -swift-version 5` in `swift:6.0-jammy` → `SWIFT_PARSE_OK`.
- Native build, package tests and Mac UI suite: GitHub-hosted CI on this branch; job/step results recorded in the handoff report.
- No physical iPhone, simulator recording, or live host was available from this environment.

## Owner / device gates — NOT RUN here

Record OS/device, build/commit, result (PASS/FAIL/NOT RUN) for each.

1. **O01 launch correctness:** on iPhone 16 Pro, make at least 20 representative opens across cold
   start, background→foreground, locked→unlocked, network off→on, and host slow/offline. Expect zero
   erroneous sign-in/onboarding screens with valid saved pairing; explicit sign-out and revocation
   still show sign-in. Capture root-state sequence if any failure is seen.
2. **O02 glass visual approval:** record three scroll offsets in Midnight and Parchment with a
   high-contrast image/table/pattern under the top band. Verify the band's colours change with live
   content, lettering softens, there is no opaque/tinted seam or Dynamic Island clipping, header
   controls remain usable, empty/long chats, Find open/close, keyboard, back swipe, and the
   Reduce Transparency/Increase Contrast fallback all look right. Send recording/stills for explicit
   owner approval before calling O02 closed.
3. **O03/O04 home and drawer:** home screenshot shows Usage → More → Settings; each opens its
   existing destination; accessibility order follows visual order. Bell drawer: seeded unread bots
   and groups, one tap clears badges, pending approvals/transcript unchanged, new unread after the
   action still appears, button disabled when nothing unread, + menu has no duplicate.
4. **O06 long press:** long-press an eligible normal own persisted message on iPhone; Edit and
   resend appears, prefills original text, Cancel leaves transcript/draft unchanged, draft replace
   confirmation works, Use in composer leaves original transcript row and requires a deliberate
   send. Test paged old message, newest message, active turn, assistant/relay message, attachment,
   existing draft, and bot/host switch while editor open; VoiceOver reaches the action.
5. **O05 performance:** baseline 848 vs candidate on the same iPhone/host/configuration over ≥20
   opens each (cold, warm, foreground, fast host, slow host, offline). Record time to first usable
   frame, cached shell paint, interactive UI, fresh host data and ready composer; p50/p95/worst.
   Verify no false login, stale host content, duplicate network sweeps, or sending before ready.
6. **G04 regression matrix:** iPhone 16 Pro + smallest supported simulator; default, largest
   standard and two accessibility text sizes; search action row, composer with keyboard/attachments,
   long titles, editor sheets, error cards; center and four-edge hit targets; VoiceOver/Switch
   Control; composer recovery (open/empty/draft, attachment pick/cancel/failure, voice denied/cancel,
   dictation/hands-free, steering/sending/interrupt, approval, offline/reconnecting, ambiguous ack);
   mixed roster semantics; search/reading, large table horizontal scroll, streaming, jump-to-latest,
   trait/width changes.
7. **G05 appearance/browser:** inspect every shipped theme at default/large text (selected, search,
   warning, link, focus, approval, sheets), composite colours on glass, 4.5:1 normal text and 3:1
   large text/actionable boundaries; Reduce Transparency, Increase Contrast, Reduce Motion; on an
   authorized test host check 320–390 px browser, touch/no-hover pins, focus order, search
   clear/short/empty/error, horizontal Markdown, session expiry/pin persistence. No live host was
   published or modified in this batch.
8. **G06 rows/performance:** on device compare 200 / 1,200 / 6,400 / 10,000 rows where practical;
   record projection/measurement counts with `DUNE_SCROLL_METER`, CPU/RSS/hitches, activity/typing
   isolation. Mac UI test duration is not a device performance benchmark.
