# Changelog

## 0.1.876

**iOS release 0.1.876 (build 876); host stays `duned 0.11.75`.** macOS remains 0.1.848 (the quote-selection guard also lands in the shared app source for the next Mac build).

- **Secrets vault editing is visible** — every saved secret row has a pencil button and a trailing **Edit** swipe action that open the existing rename/replace editor. The replacement field starts empty; leaving it blank preserves the stored value. Saved values are never fetched or displayed.
- **Revoke and remove all other devices** — Paired devices now offers a confirmed batch action that refreshes the authenticated device list, verifies the current device is present and live, excludes it from every mutation, revokes other active sessions, and removes their records (including already revoked ones). Host/account changes stop the batch; failed targets remain visible and retryable; duplicate/blank IDs are ignored. Device-list reads are fenced against host/account changes and individual controls are disabled while cleanup runs.
- **Newly selected quote survives Cancel and send** — while a cancel-and-send is waiting, selecting Reply now blocks the automatic send so the new quote isn't consumed or pointed at the wrong message; the offered text and selection stay for review.

## 0.1.875

**iOS release 0.1.875 (build 875); host companion `duned 0.11.75`.** macOS remains 0.1.848 (its attachment-warning fix is merged for the next Mac build).

- **Quoted replies survive active-turn steering** — a message that carries a quoted reply no longer enters the text-only steering path; busy-turn recovery keeps the quote and files instead of stripping reply context, and draft/navigation guards include the quote target.
- **Mac attachment picker reports only this batch's failures** — picking readable files no longer shows a stale earlier send error; only a file read failure or a file that failed to attach raises the alert (Mac source fix, merged for the next Mac build).
- **Desktop/browser child processes are reaped (`duned 0.11.75`)** — detached Xvfb/VNC/Chromium/desktop children are collected by a background reaper so zombies cannot exhaust process slots; `desktopd` waits on each child independently of the session lock and runs under tini so orphaned browser/desktop grandchildren are reaped. Both the host and desktop images need rebuilding for rollout.

## 0.1.874

**iOS card and relay fixes.** Publishes the tested Debug build 874; physical iPhone sideloading requires re-signing. macOS remains 0.1.848 and the host remains duned 0.11.74.

- Show a visible loading row for referenced cards and a Retry button after failed reads. Retrying never sends an approval or clears an answered card.
- Measure approval and task cards using their rendered content at the real column width, with bounded caching. Long key/value fields no longer clip the bottom action buttons.
- Restore known senders’ names and avatars for legacy generic Assistant relay envelopes when both recipients match the open chat. Structured identity remains authoritative and ordinary arrow-containing prose remains a normal reply.

## 0.1.872

**Consolidated iOS release.** macOS remains 0.1.848; the published host remains duned 0.11.74.

- Preserve newer drafts after failed sends, uploads and corrections, including Send after and Cancel and send. Recovery stays with the originating bot and account.
- Keep files and reply selections added during an earlier upload; only an accepted message consumes its captured files and reply. Navigation during upload cannot redirect a send to another chat.
- Roll back failed-send activity without clearing a newer host turn. Serialize queue reconciliation with edit/delete/promote and recover queued text without discarding a newer draft.
- Keep ordinary Atlas replies with arrows and colons attributed to Atlas; genuine inter-bot messages retain their sender.
- Include the 870 readable notification previews and retained completion Live Activities. Preserve the accepted native frosted chat header, unread back-pill count, full tool-call detail modal and group attachments.


## 0.1.871 (debug)

- **Atlas replies retain their sender** — legacy bot-to-bot parsing now accepts only an anchored historical `Assistant` relay header. Ordinary replies with arrows and colons, such as disk-cleanup summaries, remain normal assistant bubbles with their full text. Genuine structured bot messages and explicit relay stamps retain their attribution. Includes regression coverage for prose, malformed headers, valid historical labels and structured exchanges.

## 0.1.870

**iOS + host reliability follow-up.** iOS remains 0.1.870 (870); macOS remains 0.1.848. The host side of completion notifications is on the next `duned` release (`0.11.74`, Barks previews/retries).

- **Readable reply notifications** — local notifications, foreground peeks and host Bark replies use one Markdown-to-readable preview contract (generous 1,200-character body, preserved lists/links/code/Unicode/emoji, labels for attachments and failures, honest no-text fallback) instead of a one-line/140-character teaser. Notification payloads now carry host-scoped thread ids, bot/room deep links (`dunebot://bot/...` / `dunebot://room/...`) and stable event identities.
- **Retained completion results** — the Live Activity ends a terminal turn with its final outcome (completed/failed/cancelled/interrupted/unknown), reply snippet, elapsed time and `.default` Lock Screen retention instead of `.immediate`; completed cards are preserved across new turns and relaunches, active leftovers become honest `interrupted` results, and stale working cards say updates are unavailable. A lifecycle fence retains completion that races ahead of `Activity.request`, rejects late progress, and coalesces progress snapshots; tapping the card opens the originating conversation.
- **Completion notifications & read reconciliation** — a completed turn notifies once when the owner is not actively looking at that exact chat (selected chat in a locked/background app still notifies; only active+visible suppresses); group chats use the same rule with group/speaker identity. Foreground/background/read paths share durable dedupe, background marks advance only after a notification add succeeds, read/mark-all clears delivered reply alerts, and notification navigation is queued until pairing/roster restoration. Approval actions are scoped to the current host and pending request.
- **Host push reliability (`duned 0.11.74`)** — Bark replies carry readable multi-line Markdown-stripped previews at normal urgency (not time-sensitive), the watch watermark advances only after delivery, transient relay failures retry per device with bounded backoff/expiry, throttled replies are not consumed (the final result wins), and live presence replaces blanket human-prompt suppression.

## 0.1.869

**iOS-only release.** macOS remains at 0.1.848; no Mac build is part of this cut. The published host and web release remains `duned 0.11.72`.

- **Unread count in the back pill** — the phone's chat back control is now one glass capsule: chevron alone at zero, or chevron plus the unread number (display capped at `99+`, exact count for VoiceOver). The separate second-row "N unread" chip is gone; the lower row only exists while compacting, and header measurement no longer invalidates when the unread count changes.
- **Full tool-call details modal** — tapping a standalone tool card or any entry inside an expanded "Ran N commands" group opens a screen-owned details sheet with the complete invocation from canonical arguments, full output/result (unwrapped text plus raw JSON for exit/error fields), status, exit code, timing/notes, selectable monospaced text and Copy invocation/Copy output actions. Running, failed, cancelled and missing-data calls are inspectable with honest placeholders; the inline output preview now has its own labelled Preview/Hide preview control; group headers still expand/collapse. Live updates follow the same scoped call identity, and stale snapshots are labelled.
- **Attachment menu fixes** — bot chat's `+` card now dismisses when tapping anywhere outside it (transcript/header overlay), when the composer gains focus, or when the draft changes. Group chat's attachment menu is now the same in-place glass card anchored above the composer's `+` button (with matching outside-tap dismissal and draft-change close) instead of a centered system `confirmationDialog`.

## 0.1.866

**iOS-only release.** macOS remains at 0.1.848; no Mac build is part of this cut. The published host and web release remains `duned 0.11.70`.

- **Unsent draft protection** — editing or retrying a queued message now refuses before deleting the host row when a different unsent draft is in the composer; chat starters ask "Replace your current draft?" before overwriting unsent text on iPhone and Mac; navigation or edits during a live-turn lookup cancel the send instead of consuming newer text; a busy-turn `409 turn_running` retry no longer clears the next draft written while the send was in flight.
- **Browser Markdown parsing fixes (host source `duned 0.11.72`, next host cut)** — indented (1–3 spaces) headings render as headings; repeated, spaced and underscore thematic breaks render as rules and interrupt bullet/ordered lists; inline code at the start of a table row no longer ends the table; quotes accept `>` without a following space; repeated alignment colons stay literal instead of becoming tables; heading, quote and list rows above a table delimiter no longer become table headers; paired guillemets stay outside bare URLs; CJK sentence endings `。！？` stay out of bare URLs while remaining valid inside paths.

## 0.1.865

**iOS-only release.** macOS remains at 0.1.848; no Mac build is part of this cut. The published host and web release remains `duned 0.11.70` (the app also works with hosts advertising the schema-9 room features).

- **Frosted-glass chat header** — bot chats use the live native soft scroll-edge blur under the floating header (upright transcript, real UIKit effect, header controls registered as the scroll-edge element), and group rooms use native scroll-edge chrome with the title/back/menu, member roster, search and rename controls in a safe-area bar. Sharp text fades progressively into the blurred band with no seam or painted gradient; Reduce Transparency and Increase Contrast have legible fallbacks. Earlier iOS falls back to the material header.
- **Transcript row cropping fixed** — rows intersecting the status area or home indicator no longer inherit safe-area insets inside their fixed-height cells; message bubbles render to their full premeasured height and bottom padding instead of being sliced.
- **Group chat reliability** — stable client event ids and a recoverable send outbox; group attachments with HEIC/HEIF conversion to real JPEG, immutable per-file outbox snapshots, stable upload ids, receipt digest/size checks, retry and reconciliation safety, bounded asset cache with verified offline viewing, zoomable image preview/Quick Look/file Share, and accepted-send progress through bots-working/partial/interrupted states. Group paging drains the delivered cursor, unread counts drain all pages and stay fenced against stale answers, roster/transcript/drafts/outbox are cached per host/account scope, banded swipe-back and native header/find behavior are preserved.
- **Scroll responsiveness and previews** — the swipe-back recognizer no longer delays transcript scrolling (`require(toFail:)` removed, hierarchy poll gone); plain previews skip AttributedString and styled previews are cached in view state.
- **Photos and files from the composer** — every attachment path prepares images through the shared pipeline: HEIC/HEIF and mislabeled images become real JPEG bytes with matching names, valid JPEG/PNG/WebP keep their bytes with honest extensions, fake/animated images are refused, and per-file/message limits are enforced visibly.
- **Group navigation and search** — room list includes unread/last-message previews, group rows open from the bell/drawer, room Find/search scopes to rooms, near-bottom following and newer-message jumping preserve anchors, and disbanded rooms are read-only.
## 0.1.861 (debug diagnostic)

- **Direct-chat blur investigation** — Debug-only selector above the composer switches between the 860 reference, a completely unmasked UIKit backdrop, a SwiftUI material sibling, a SwiftUI tapered backdrop sibling, and native soft effects on either logical edge of the actual inverted table. Native bottom is the default; older iOS falls back to the unmasked UIKit probe. Release mode retains the baseline; no changes to group chats or transcript layout/scroll state. Diagnostic candidate, not a visually approved fix.

## 0.1.860

- **Backdrop blur fix** — the floating header's blur gradient now masks the `UIVisualEffectView`'s own layer directly (`effectView.layer.mask`) instead of `UIView.mask`, which was leaving the material tint/opacity fade without live backdrop blur on device. The backdrop is also explicitly brought to the front of the transcript container on layout.

## 0.1.859

- **Progressive frosted-glass header backdrop (iOS)** — replaced the ancestor-layer-masked blur with a direct `UIVisualEffectView.mask` gradient on an upright, full-width live backdrop behind the floating chat header. Coverage follows physical screen top + real window safe area + measured floating header height + short taper; search/status rows expand it automatically without touching content insets or scroll behavior. Reduce Transparency uses a solid page fallback; Increase Contrast alone keeps the real blur with a subordinate veil; normal mode is pure live blur. Group rooms get the same progressive backdrop behind the floating roster strip.

## 0.1.858

- **HEIC fix** — Photos/Files/paste/individual attachments now share one image preparation pipeline: HEIC/HEIF and mislabeled images are converted to real JPEG with `.jpg` names (bounded off-main ImageIO ladder, orientation baked, metadata stripped on conversion); valid JPEG/PNG/WebP keep original bytes with honest extensions; fake/animated/unsupported images are refused explicitly instead of being relabelled.
- **Immutable attachment outbox** — draft files have UUID identities and SHA-256 manifests; outbox items own their exact file snapshots, upload with stable per-file ids, verify receipt digest/size and require a complete manifest before send; retry uses vault bytes even after composer files are cleared; settling/reconciliation only touches exact snapshot ids/revision; ordinary Send cannot duplicate an unconfirmed snapshot; cache reset preserves drafts/outbox/staging.
- **Host staging/recovery hardening (candidate, pending deployment)** — upload retry validates existing staged bytes and refreshes expired staging under the same identity; atomic quota/duplicate reservation; restart recovery marks interrupted sends without re-running member turns; member work lease and per-room send queue; member copies verified and cleaned after each turn.
- **Accepted group progress** — accepted sends are tracked separately from the outbox and followed through bots-working/completed/partial/interrupted states with per-member status and resume after reopen; no fake Stop.
- **Room attachment cache/viewer** — verified, scope-keyed disk cache with SHA-256/size checks and 100 MB eviction; offline cached previews survive relaunch; file-backed Share, zoomable image viewer and Quick Look on iOS.
- **Unread ordering** — per-room read request order guard prevents an older unread count from replacing a newer answer.

## 0.1.856

- **Scroll responsiveness fix** — the full-screen swipe recognizer no longer makes the transcript scroll pan wait for it (`require(toFail:)` removed), so scrolling starts on the first pixel of a drag instead of after a ~14 pt delay. The old 4 Hz hierarchy walk that re-claimed every scroll pan is gone; the lightweight delegate re-arm now runs once a second, and only the edge recogniser does a per-touch protected check.
- **Lighter message previews** — plain previews bypass AttributedString construction entirely, and styled previews are computed once into view state (updating only when the raw preview changes) instead of looking up/building the attributed value on every row body evaluation. Composer protection and the styled Markdown previews are unchanged.

## 0.1.855

- **Group chat send safety** — group messages now get a stable client event id; failed/ambiguous sends keep the draft and a scoped recoverable outbox instead of silently clearing text. Rejected sends can be retried with the same identity; timeouts are reconciled by exact event id and never auto-resent; reopening converts an in-flight send to unconfirmed.
- **Group attachment gate** — the direct host accepts text + event_id only, so the app stops sending attachment fields it ignored or claiming uploads. The paperclip is hidden with an explanation, file-only/text+file sends are blocked without losing input, picked files are bounded and read asynchronously with visible errors.
- **Room paging and sync** — forward paging drains with the delivered cursor instead of jumping to `latest_seq`, detects missing ranges instead of skipping them, supports backward history with anchor preservation, coalesces resets with in-flight polls, and backs off while off screen.
- **Room navigation parity** — pushed group chats use the full-width swipe back with composer/search/rename fields protected by the G01 region, keeping the native header and single path reconciliation.
- **Room unread and notifications** — the bell/drawer now include group rows (faces, count, preview, timestamp, direct open), empty rooms store a zero baseline, opening does not stamp unread history before load, counts drain all pages, and delayed answers cannot overwrite a cleared or newer state.
- **Room offline cache and scope** — room roster, bounded recent transcript, drafts and outbox are cached per host/account scope; offline rooms restore with Retry now; host switches clear room state and late responses are fenced.
- **Room lifecycle and UX** — list errors show Retry instead of “No group chats yet”; delete/create failures are surfaced and cancellable; malformed payloads fail explicitly; disbanded rooms are read-only; owner/system previews, system rows, near-bottom scroll following, New messages jump, search scope, scoped cached reactions, read-aloud stop state and 44 pt actions are in this cut.

## 0.1.854

**iOS-only release.** macOS remains at 0.1.848; no Mac build is part of this cut.

- **Composer gestures stay in the composer** — text selection, cursor/caret drags and all controls inside the composer no longer trigger the swipe-back to the bot list. A non-interactive geometry marker reads the live composer/handle area in host coordinates at touch-down, ownership is latched at the first touch, and the editor's own scroll pans are excluded from navigation claims.
- **Styled Markdown previews** — the iOS bot-list message preview now renders bold, italic, strikethrough and inline code from the shared inline Markdown parser on a bounded single line. Links remain readable labels and are not tappable; code-fence excerpts stay literal; the plain string remains the accessibility label, search text and notification body, with a bounded render cache.
- **Reliable unread state** — stale/equal read-through timestamps can no longer clear a genuinely new unread event. Clearing badges without a known host watermark uses a persisted, account-scoped pending-clear intent instead of a device-clock future mark; the next authoritative record resolves it while keeping a newer reply unread. In-flight preview answers preserve unread events that arrived during the request and no longer roll back preview text, time or order.
- **Truly bounded reconnect** — recovery probes and start passes run under a hard monotonic 60 s budget with cancellation that does not wait for a stalled operation; attempt-id/TaskLocal fences stop retired attempts from publishing connected or authorized later. Backoff, cooldown, auth/TLS stop, Retry interruption and a single coordinator remain.
- **Remote actions and cache consistency** — all remaining non-UI mutations (tasks, routines, rooms, imports/restores, host-update press, integration/vault/settings writes) require an authenticated live connection. Coherent categorized cached rosters and authoritative empty-roster clearing are retained.
- **Live Activity and conversation polish** — terminal-only card ending with immediate dismissal, idempotent lifecycle, model-published turn identity, queued-edit adoption, tool-run geometry/search, offline transcript reading and settings/scope fences carried forward from the 0.1.850–0.1.853 batches.
- **Version alignment** — the share and Live Activity extensions inherit the app's marketing version and build number; CI validates the archive and packaged IPA parent plus every embedded `.appex` before upload.
- **Build 854** — unsigned Debug IPA; plist verification confirms parent and both extensions at 0.1.854 (854).

## 0.1.853

- **Live Activity turn identity** — card start/end comes from the model's authoritative turn and completed-turn state instead of reading streaming state, so an old card cannot end a newer turn; guarded remote mutation methods return their values after adding the authorization gate.
- **Home floating pill** — order remains Usage → More → Settings → Notifications with the top trailing plus button and independent unread/host-update indicators.

## 0.1.852

- **Composer activation fixed** — the post-open navigation fence no longer requires the pre-open epoch after the session id legitimately bumps it, so the composer enables immediately on chat open; removed a duplicate memory-restore log.

## 0.1.851

- **Queued edit and send fixes** — queued-row reconcile removes stale local optimistic rows on authoritative pages, queued edits adopt in the existing task without body type-check blowup, and per-route error/scope fences keep queue failures out of `lastSendError`.

## 0.1.850

- **Offline reading and cache scope** — cached transcript age resets on bot switch, cached historical requests are never shown as live approvals, quiet-stream wording matches the actual heartbeat/turn-state check, and cache setting results are fenced against a host switch mid-await.

## 0.1.849

- **No false login on launch** — the phone keeps a saved host open while its Keychain credential is temporarily unreadable (locked device/protected data), showing Connecting and retrying automatically instead of flashing the sign-in screen; a genuinely missing or revoked credential still signs out. The first paired/cached launch now reveals the shell immediately while network reads continue behind the banner, rather than holding a splash for the host.
- **Transparent glass header on iOS chat** — the top band is a real blur of the live transcript from the status bar/Dynamic Island through the floating header, with a soft spatial fade and no painted canvas strip in normal mode. Reduce Transparency/Increase Contrast keep a designed solid fallback; the effect never intercepts touches.
- **Home pill and notifications drawer** — home order is Provider usage → More → Settings (Settings rightmost). Mark all as read moved from the + menu into the bell/waiting drawer, disabled when nothing is unread.
- **Edit and resend on own messages** — long-pressing an eligible own persisted message now offers Edit and resend, opening a prefilled editor that explains the original stays in the transcript, confirms before replacing an existing draft, and places the edited text in the composer for a deliberate send (the host protocol has no in-place edit).
- **Identity-scoped routes and writes** — route invalidation keys on the canonical paired origin instead of the display name; rename, reset and attachment picker results are checked against the captured host/bot/session before applying.
- **Find and Settings polish** — phone Find targets the exact premeasured tool card inside a long expanded run, reveals a collapsed match body, and adds an accessible one-tap clear; Storage measures usage on entry (showing — until measured) and the runtime sign-in row shows an authoritative update count only after the board is read.

## 0.1.848

- **UI/UX follow-up batch** — the phone's search bar, drawer title/rows, voice hint, delivery notices and error bars adapt to accessibility text sizes; the context gauge scales with its text style and distinguishes an unreported context (`—`) from a measured zero (`0/window`).
- **Safe sheet dismissal** — Notes, Soul/Memory editors and the new skill/MCP forms confirm before discarding unsaved edits; typed conversation routes and roster sheets reset when the bot changes or a bot disappears, and host changes close stale sheets.
- **Reading and Find** — a phone Find match inside a folded tool run expands that run and scrolls to the actual row; pending attachment chips show overflow and have 44 pt remove targets.
- **Roster and Settings** — empty roster states offer Clear search / Show hidden bots on both platforms; the Mac fixture includes a long bot title; phone Settings is now a task index with a host summary, grouped destinations, and detail loads moved from the root to their subpages.
- **Fixture diagnostics** — the blocking-alert window guard fails closed when the window list is unavailable and its permission-dialog predicate is covered by a deterministic test.

## 0.1.847

- **UI/UX audit batch** — typed single-root sheet routes for the phone conversation and roster with queued sheet-to-sheet transitions; 44 pt touch targets in the composer and shared controls; keyboard-reachable controls with a quiet Tab-only focus ring and VoiceOver default hands-free voice activation; visible Find on Mac and phone with loaded-history scope and spoken match counts; offline Mac UI-test fixture skips Sparkle, prefetch and launch update checks and fails on unexpected OS permission alerts; Settings quick-access overview; clearer drawer labels/hints; connecting banner and honest offline copy; Reduce Transparency / Increase Contrast glass fallback; web pin touch visibility and search focus ring; contract and Swift tests for the new behaviour.

## 0.1.842

- **Native Markdown edge cases** — indented dividers are recognized before bullets (#104), tab-separated numbered steps interrupt prose and end tables (#105), triple-backtick inline code no longer stops a table row (#106), and ten-digit numeric identifiers stay literal while nine-digit steps still list (#107).
- **Browser Markdown numeric identifiers** — the host (`duned` 0.11.69) keeps long numeric identifiers literal in lists and tables (#110).
- **Transcript performance** — memoized native transcript projection and fewer streaming state updates (#109), batched live reasoning on the shared frame clock (#111), reused unchanged row drafts across live updates (#112), coalesced cache writes with live frame instrumentation (#113), isolated live reply/reasoning observation (#114), isolated live tool updates with memoized task-board projection (#115), and row-local draft invalidation (#117).
- **Transcript measurement tool** — reproducible `Tools/bench_transcript.py` comparison for `DUNE_SCROLL_METER` logs (#116).

## 0.1.838

- **iPhone status row always shows a word** — when no live tool call is in flight, the shared working-status line now falls back to the bot's current state word (`Working…`, `Thinking…`, `Analysing…`, `Reading…`) instead of returning an empty string, while a live tool phrase still replaces it and terminal states keep their word.
- **Completed tools stop looking like running tools** — `AppModel.runningLiveToolIDs` exposes only live tools with `isRunning`, and the iPhone conversation and row cards use it for their running flags so a finished command run no longer keeps a spinner or “Running N commands…”.
- **Crash-safe iPhone transcript row updates** — when row ids differ and common rows stay in order, changed common rows now reload the table wholesale instead of mixing `reloadRows` with insert/delete in one batch update; pure prepends and appends still use the delete/insert batch path, and empty-to-empty updates return without leaving `isApplying` set.

- **Reply banners count earlier replies correctly** — the iPhone reply peek counts distinct consecutive replies from the same bot (#88), and the Mac banner counts earlier replies when replacing the visible banner (#89).
- **Native Markdown recognizes indented and tabbed block syntax** — headings after up to three spaces (#102) and optional closing hashes (#90) are handled; indented bullets (#91), numbered steps (#93) and quotes/alert lines (#92), tabbed bullet markers (#103), and indented opening code fences (#94) interrupt paragraphs correctly; repeated and spaced dividers are recognized (#101).
- **Native Markdown tables stay intact** — tables stop before numbered steps (#95), tilde-fenced code (#97), and tabbed bullets (#103); issue references (#100) and escaped or unmatched backticks (#98, #99) no longer break row detection or column counts.
- **Superseded iOS transcript heights cancel cleanly** — height measurements canceled for older rows no longer hide a newer resize (#96).

## 0.1.837

- **Expanded long messages keep their full height** — the message layout fingerprint now includes whether its body is expanded, so expanding or collapsing invalidates the cached fixed row height and reloads the row instead of overlapping the next message block.
- **Timestamps no longer clip** — timestamp measurement now uses the same 10 pt monospaced font it draws with, and the label renders single-line at its fixed size inside the reserved trailing band, keeping longer labels such as `Yesterday, 14:40` intact.

## 0.1.836

- **iPhone bubble sizing at the drawn wrap width** — user whole, long-preview and expanded prose now render through the measured TextKit `MobileSelectableText` path with selection disabled, keeping fixed-height rows in sync with their attributes and letting the message long press win. Bubbles measure their preferred content width, then remeasure height at that width so an extra wrapped line is reserved; timestamp and minimum-bubble expansion stay conservative without a geometry feedback loop.
- **Full-bubble long press** — one bubble-sized surface spans the measured bubble frame, background, text and non-hit-testable timestamp, with a simultaneous 0.35 s long press that raises the existing action card while preserving link, attachment and reaction taps.

## 0.1.835

- **Top-only iPhone chat glass band** — the chat header's material now measures the safe-area height above the floating header and draws from the physical screen edge to the header's top boundary, following rotation and safe-area changes. The glass band uses a `systemThinMaterial` blur inside a clear host, mask stops `[0, 0.55, 1]`, a restrained page wash `[0.18, 0.08, 0]` at stops `[0, 0.45, 1]`, dynamic light/dark colour, and a Reduce Transparency fallback.
- **No bottom fade in chat** — the composer fade and its bottom-fade geometry are removed while the composer capsule material, measured composer height, bottom inset and reserved jump band stay intact. The jump band is transparent, without its page-colour gradient, so the button and transcript content still clear each other.

## 0.1.834

- **Fresh iPhone chat presentation** — the active conversation is rebuilt from header through composer around a new fixed-height row model and a new flipped table controller. Rows are measured ahead of time with the same TextKit metrics used to draw them; the table has `estimatedRowHeight = 0` and never self-sizes or feeds a proposed height back.
- **Bubble rhythm and in-bubble timestamps** — consecutive same-speaker bubbles join corners with a 4 pt run gap, speaker changes use 14 pt, ordinary turn gaps use 6 pt, and a run breaks after 300 s, on a reaction, or on card/chrome switches. The timestamp now sits inside the bubble bottom-trailing (12 pt trailing, 7 pt bottom) with its band reserved so it cannot overlap text.
- **Reader position and streaming** — row identity stays stable, prepends retain the visible row through anchors, card growth updates only its own fixed height and holds the anchor, and live-end growth is carried without restarting a glide. The jump control appears only away from the bottom in its own clear band above the composer, and the composer and header each carry a soft screen-edge material fade.

## 0.1.833

- **Clean transcript layout rebuild** — heights are premeasured with the same `UIHostingConfiguration` cell and UIKit fitting pass used on screen (not a detached `UIHostingController`), with margins/minimum size zero and an exact width + Dynamic Type cache. Message body, each native card, and timestamp/reaction metadata are separate stable table rows. Async card growth now remeasures only its own cell, waits until scrolling ends, and restores the reading anchor; visual-only state no longer invalidates all row heights.

## 0.1.832

- **Gap fixed at its real source** — `UIHostingConfiguration` insets content by the cell's layout margins (8 pt top + 8 pt bottom) and enforces a default 44 pt minimum height; row cells now zero their layout margins and set `minSize(width: nil, height: 0)`, so a precomputed fixed row height is exactly the SwiftUI row's intrinsic height and the row's own 16 pt vertical padding is the gap. No magic padding constant.
- **Chat-header glass like a standard chat bar** — the top fade now uses a `systemThinMaterial` blur held fully opaque from the screen's top edge through the header and feathered out over the last 34 pt, under a light 0.18 page veil; rows passing beneath the header frost like Swiftgram/Messages.


## 0.1.831

- **Restore the 16 pt cell padding on fixed heights** — both the initial measured height and the live intrinsic-height update add the outer vertical padding the hosting configuration leaves out, so fixed-height cells no longer sit shorter than their message blocks and overlap them.


## 0.1.830

- **Scrolling stops self-sizing: HQ-style fixed row heights with live card growth** — cells use measured fixed heights again (`rowHeight = 0`, `estimatedRowHeight = 0`), so UIKit never re-sizes rows while scrolling. Each hosted row is vertically fixed-size and reports its true intrinsic height through a geometry preference; when a card loads or a block expands, the height is updated in place (queued behind a drag/deceleration) while holding the reading anchor, with no layout feedback loop.


## 0.1.829

- **Stop the row-height bounce while scrolling** — the self-sizing cells' actual height equals the hosting controller's measured content height, but `estimatedHeightForRowAt` was adding 16 pt to every estimate, so UIKit shifted the scroll offset as each row entered. Estimates now use the exact measured height.
- **Cards, reactions and timestamps no longer live inside the message bubble** — for card replies only the prose gets the reply bubble; each `::card` renders as its own surface below, and the timestamp sits outside the bubble (reaction glyphs were already outside).


## 0.1.828

- **Fix the card overlap crash and restore exact card heights** — removes the geometry-preference height feedback loop that reloaded rows during layout and crashed the app. Cells self-size again (`rowHeight = automaticDimension`, with HQ-style `UIHostingConfiguration`), while the measured heights feed UIKit's `estimatedHeightForRowAt` only, so scroll geometry stays close without ever locking a card to a stale height.


## 0.1.827

- **Cards and messages stop overlapping** — every hosted row now reports its real laid-out SwiftUI height through a geometry preference; when a card finishes loading, an attachment arrives, or a row expands, the coordinator updates that row's cached height and reloads it while holding the reading anchor. Stable rows keep their precomputed fixed heights, so scrolling stays smooth without bounce.


## 0.1.826

- **Restore the gap between transcript message blocks** — measured row heights now include the 16 pt outer vertical padding (`ceil(size.height) + 16`) that the hosting controller's size omits but the self-sizing cells used to carry, so adjacent cards no longer touch and their timestamps have their padding back.


## 0.1.825

- **Transcript rows no longer bounce while scrolling; top blur actually renders** — row heights are now measured and cached before the table sees a row (`estimatedRowHeight = 0`, fixed `heightForRowAt`), matching HQ's precomputed layouts so cells never self-size mid-scroll. The fade's blur is now masked through a plain wrapper view instead of masking the `UIVisualEffectView` itself, keeping the live backdrop under the gradient so the frost shows.


## 0.1.824

- **Top fade gets its glass blur back and stops stuttering** — the stand-in no longer reassigns its blur mask and wash colours on every layout (which invalidated the live backdrop and made scrolling through the fade stutter); colours and mask are set only when appearance or accessibility changes, like HQ. The blur now stays whole through the header foot (`chromeTop * 0.75`) before fading out, so text passing beneath the header frosts like HQ instead of only dimming.


## 0.1.823

- **More see-through top fade, and the bottom reaches the screen edge** — the top stand-in's page wash is lightened to HQ's see-through look (0.24 → 0.11 → 0) so scrolled rows show through the blur; the fade ends at the header foot + 10 pt like HQ. The transcript and edge host now extend to the bottom edge behind the home indicator; HQ's soft bottom edge effect is left on for phones and the visual bottom inset adds the container's safe-area bottom so the last row clears the composer.


## 0.1.822

- **Top fade now reaches the screen edge** — the transcript table and its HQ-style stand-in fade extend under the status bar (`ignoresSafeArea(.container, edges: .top)`); the fade height and visual top inset add the container's safe-area top, so the blur starts at the very top of the display and the header overlay stays below the status bar.


## 0.1.821

- **Chat top fade matches HQ's iOS implementation** — adds HQ's `ChatEdgeStandIn` equivalent: an ultra-thin material blur held whole behind the header and masked through the glass controls to nothing at its foot, under a light page-colour wash, above the still edge host. The system top edge effect is hidden in the Native look exactly as HQ does it.
- **Reply banner is compact again** — the blue accent capsule is pinned to the two-line text height (34 pt) and the banner refuses vertical expansion, so it stays a slim well inside the composer instead of ballooning to half the screen.


## 0.1.820

- **Top-bar liquid-glass fade restored on iOS** — the transcript table now sits inside a still, unflipped `UIScrollView` edge host with a soft `UIScrollEdgeEffect` and a `UIScrollEdgeElementContainerInteraction` over the floating header, the same technique HQ uses. Rows passing under the chat header blur and fade again instead of cutting off cleanly beneath the glass controls.
- **Reply-to banner restyled like the reference** — when replying to a specific message on the phone, the strip now lives inside the composer card above the field: a lifted rounded well with a blue vertical accent, a bold blue "Replying to <name>" label, one muted truncated line of the quoted message, and a bare × on the right. The old thin inline arrow row above the composer is gone.


## 0.1.819

- **Fix upside-down transcript text and the flat chat header after the table port** — the flipped transcript table now counter-flips the hosted SwiftUI rows with a scale effect (cell content-view transforms are ignored by `UIHostingConfiguration`), so glyphs and line order read upright. The chat header is an overlay on the table on every iOS version so rows scroll beneath its Liquid Glass controls again and the glass has content to refract, restoring the top-bar transparency.


## 0.1.818

- **Chat scrolling now uses HQ's native table architecture** — the iOS transcript is a flipped `UITableView` with cell reuse, prefetching, native pan/momentum, exact row height updates, bottom pinning while following, and a reading anchor held while browsing history when rows arrive. The SwiftUI `ScrollViewReader`/`LazyVStack` and the competing SwiftUI drag/tap gestures are gone; the right-edge drawer swipe is its own `UIScreenEdgePanGestureRecognizer`.


## 0.1.817

- **Floating liquid-glass bottom pill on the iOS home screen** — the usage dial, Settings gear and More grid moved out of the top bar into a centered floating glass capsule near the thumb, matching the chat composer. The top bar keeps search on the left and the bell plus the + menu on the right; the pill shows only on the bot list/home screen (not inside chats) and hides while searching.
- **Your own messages no longer trigger reply notifications or unread badges** — only an assistant row can raise a banner or badge; a user message used as the newest preview now just updates the bot row ordering/preview. Fixed in the live roster, the bridge previews feed and the iOS background refresh. The iPhone Live Activity also stops showing your own request text on the lock screen; it shows the bot's status and reply only.


## 0.1.815

- **Thought blocks now sit inline between tool calls** — during a turn, each reasoning stretch becomes its own flat Thought block in the order it happened, with the tool rows between them, instead of one reasoning block collected after all the tools. Completed Thought segments and tool rows are written to the transcript in that same order on both iPhone and Mac.


## 0.1.814

- **Thought rows match Hermes** — reasoning appears inline as a flat "Thought" label with an inline chevron and italic muted body, expanded by default, on both iPhone and Mac. Tap "Thought" to collapse it. Finished reasoning rows on the Mac are now collapsible too, and the boxed "Reasoning" card with the sparkle icon is gone.


## 0.1.813

- **A visible More hub** — the bot list has a More button opening a tile grid with search and pinning: Jobs, Usage, Status, Tasks, Artifacts and Settings. The Mac sidebar's floor has the same More button; pinned and latest artifacts appear as a shelf of live tiles at the top of the hub.
- **Queue strip above the composer** — while a turn is running, messages waiting behind it are shown as numbered rows above the message box with Edit (puts the words back in the draft and removes the queued copy), Send now (promotes it and stops the current turn so it fires next) and Delete (cancels it before the model sees it). The host gained delete and send-now queue routes, and transcript rows now carry their queue position.
- **Usage and Status pages** — Usage shows 7/30/90-day tokens, cost and turns with a daily bar chart plus per-model and per-bot totals from the host's own `turn_usage` table; Status shows host health, version, bot/routine/open-task counts and the newest audit records.
- **Tasks and Artifacts** — a host-synced to-do list (add, tick, delete) and a gallery of files in every bot's workspace (up to 150, newest first), with per-device pins that drive the More hub shelf.
- **Share chat** — the chat drawer has a Share chat row opening an export sheet for Markdown, HTML or JSON with a preview and the system share sheet.
- **Mac parity** — the Mac gets the foreground reply capsule (click opens that bot, swipe up dismisses), a Quote action in the message menu that puts the message into the composer as a quote, and a Search earlier button in find. The composer-docked approval inbox was already on the Mac.


## 0.1.812

- **Empty chats offer three starters** — on the phone and the Mac, a fresh chat with a bot now offers three suggestions (e.g. "Review recent changes" for a developer bot, "Compare my options" for a research bot). Tapping one fills the composer draft for editing; it never sends on its own.
- **Foreground replies stay out of the way** — while the app is open, a reply from another bot arrives as a glass capsule under the top edge with the bot's own face, its name, two lines and a "+N" count for others behind it. Tap opens that chat; swipe up dismisses; it leaves by itself after a few seconds.
- **Every bot's jobs in one hub** — Settings now has a Scheduled jobs screen (phone and Mac) grouping all bots' routines into Needs attention, Scheduled, Paused and Completed, with each job's last 20 runs, last error, and Run now / Pause / Resume / Delete. The host now returns run history with the routines list.
- **Waiting approvals and questions dock over the composer** — a pending request no longer throws a modal over the chat on arrival: it sits just above the message box, folds to one line, counts extras behind it ("+1"), and keeps the same Allow / Deny / answer buttons.
- **Approval notifications can be answered from the banner** — an approval arriving while the app is not active now carries Approve Once and Deny actions (also on Apple Watch); answering removes the notice and sends the decision.
- **Quote just the words you selected** — selecting part of a reply in the iOS selection view adds a Quote action to the edit menu; it puts only that fragment in the reply target and focuses the composer.
- **Search finds older messages** — when an in-chat search only covers the loaded stretch, a "Search earlier messages" control under the field loads the next older page and keeps searching.
- **Share to Dunebot from any app** — a Share extension accepts text or a link and opens Dunebot with it staged in the composer of the last chat (no App Group or credentials involved).

## 0.1.811

- **Markdown edge cases fixed on Mac and iOS** — tilde-fenced and indented-fence examples stay inside code blocks and prose after an indented closing fence stays prose (#81, #82); Windows CRLF lines no longer merge into one line (#83); a divider followed by trailing whitespace still draws a rule (#84); plus-prefixed lists render as bullets (#85); and a leading `#` in an issue reference (`#123 resolved`) stays literal instead of becoming a heading (#86).
- **The Live Activity refreshes when a bot waits on an approval** — the pending-request subscription hands its update to the next main-queue turn, so the card reads "Waiting for you" the moment the request is stored (#87).

## 0.1.810

- **The Live Activity follows HQ: a ticking clock and the live tool-call trail** — a running turn's Lock Screen card and expanded Dynamic Island now tick live with a system timer (width-pinned by a hidden digits twin so it cannot widen the card or the pill) and a finished turn shows how long it took in words ("45 s", "2 min"). The card and expanded island name the running tool call in the same words the in-chat status line uses ("Running npm test…", "Reading package.json…"), list up to two calls behind it with ticks and the step count, and name "Done · N steps" at the end. The compact pill stays the status word only, with no timer.
- **Opening a bot chat lands straight on the newest message** — the phone transcript is bottom-anchored from its first layout instead of painting the top of the session and jumping down once the open settles.

## 0.1.808

- **A live tool call stays readable and never leaves a blank gap** — the status line holds a call for at least 1 second (a fast read or glob can no longer flash past), keeps the last call visible between calls instead of falling back to a bare timer, and only replaces it when the next call has had its turn; ending the turn clears the hold.
- **Nested Markdown examples stay inside native code blocks** — a fenced sample containing its own backtick line no longer closes early on the Mac or phone; the closing fence must match the opening fence's width (#80).

## 0.1.807

- **A card choice is silent and never comes back as a chat bubble** — tapping an option on a native approval card now sends its action text to the bot as a hidden prompt: the bot acts on it, the card shows its resolved tick, and no device draws "APPROVE c-…" as a message the person typed (not immediately, not after reloading the transcript, and not on another device — the host stores that row with a hidden `card` kind that every shown-transcript reader leaves out). This also covers a card answered while a turn is already running.
- **The status line names only real work** — between tool calls the row is the bot's moving face and the clock, with no guessed "Analysing…" / "Thinking…" word flipping in and out beside the live tool call; a live call is the only phrase while the bot works, and "Waiting for you" / "Blocked" / "Done" still take over when the turn stops or ends.
- **An answered card stays answered** — the tick and lock this device gave a card are remembered by session + card id, not only by the message row that showed it, and survive the row being re-keyed from a live message to a stored one and a relaunch. So a card whose host file still says unresolved (the bot never wrote `resolved`) no longer comes back active and re-sends the same APPROVE message on a second tap.

## 0.1.805

- **An answered approval card stays answered** — the tick and lock this device gave a card are remembered by session + card id, not only by the message row that showed it, and survive the row being re-keyed from a live message to a stored one and a relaunch. So a card whose host file still says unresolved (the bot never wrote `resolved`) no longer comes back active and re-sends the same APPROVE message on a second tap.

## 0.1.804

- **A chat no longer sits on "Opening…" after a swipe-back or a phone wake-up**: two causes fixed. A row tap during a pop, or on a stale path, now always pushes its screen (the path is emptied first when the list is the visible root) and a re-tap on a row whose open is in flight pushes and joins that open instead of dying. And the five-minute access-token mint is bounded to two 5 s attempts instead of one 20 s stall, while returning to the foreground pre-warms the token beside the face refresh — so one dead socket after sleep can no longer freeze every request and the opening screen behind it.
- **The live status text shimmers like HQ's** — while the bot is working, a band `4ch + 80` wide leaning 15° sweeps across the state line at 200 pt/s and rests inside its 2 s lap: dark mode lights the glyphs up, light mode dims them, with HQ's 17-stop sine falloff; every shimmer reads the same clock and Reduce Motion turns it off. A waiting, failed or finished state holds still.
- **Reply alerts render inline Markdown** — bold, links and code inside `> [!NOTE]`-style callouts now draw formatted instead of showing literal markers (#77).
- **Code blocks keep their leading blank lines** — a fenced sample that starts with an empty line no longer loses it on the Mac or phone (#78).
- **A late conversation open can no longer clear a same-bot Retry** — only the open that still owns the generation clears the indicator (#76), and iOS search scans only the visible streaming remainder so stale search hits are gone (#75).
- **The state line keeps one row; launch still opens on roster + session.**

## 0.1.803

- **Faster launch — the splash lifts on the roster and session, not on a chain of enrichment reads**: the roster is read once instead of twice, the bot list's preview sweep no longer holds the roster's answer, and the categories, model label and host-update check now load in parallel after the gate has opened rather than one round trip after another ahead of it.
- **One live status row, no fighting**: the turn keeps one WorkingStatus row from the first token to the last — the bot's moving face, the clock, and either the call in flight ("Running npm test…") or, between calls, the state word ("Thinking…"). The plain state line no longer swaps in when a step is absent, a waiting/failed/finished state always wins over a stale running step, and the folded tool-run header is a quiet count again instead of a second face-and-phrase row repeating the status line.

## 0.1.802

- **The phone's category headers drop the ⋯ menu** — arranging a category is on its long press (Move Up / Move Down) only, and the empty gutter the menu reserved is gone, so the bot rows and headings run to their own trailing edge.

## 0.1.801

- **The phone's bot list drops the ⋯ menu beside every row** — the rows read clean again; a long press (and the swipe actions) still open the row's menu: Bot Settings, sessions, category, previous conversations, pin and hide.
- **Agent runtimes shows only the runtime's current version** — the stale baked image pin ("image 2.4.5") is gone from the phone and Mac rows; the line reads the version the runtime is on now (v2.6.4) with its update state beside it.

## 0.1.800

- **Bot replies arrive as chat blocks in a rounded reply surface** — the whole answer sits in one 18 pt rounded block raised slightly off the canvas (14 × 8 pt padding on the phone, 12 × 7 on the Mac), with 11 pt between its blocks, so an answer reads as one object instead of loose lines.
- **GitHub-style alerts draw as tinted callout cards** — `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` and `[!CAUTION]` quotes are consumed into an alert block: a 10 pt rounded card in the kind's tint with a symbol, a 13 pt semibold title and the body beneath. A horizontal rule is now quiet space (12 pt) rather than a drawn hairline.
- **The state line says what the bot is doing this moment, beside its moving face** — while a tool runs, the one-line status row reads the call in words ("Running npm test…", "Reading Thing.swift", "Searching the web for swiftui scroll edge effect") instead of only "Working…": a phrase builder turns the common tools and harness aliases (bash, Read, Glob, WebSearch…) into a verb and a short subject, cuts long subjects at 36 characters, folds `cd … &&` and `sudo` commands to their words and masks tokens. A step change reels up and the next comes in from below over 0.24 s (fast-out curve, no fade); Reduce Motion swaps words in place. The row keeps the bot's own avatar animation as its indicator.
- **A folded tool run shows the bot's face and its running step** — the run header's dot becomes the bot's moving avatar in the run's activity, and its title turns over to the call in flight, the same reel as the status row.
- **Alerts, reply blocks and rules render the same in both shells** — phone and Mac markdown renderers share the callout view and spacing.

## 0.1.799

- **Swiping back out of a chat no longer leaves that bot's row stuck on "Opening…" with dead taps**: the finger-tracked pop ran on UIKit's navigation controller without shrinking SwiftUI's navigation path, so a tap on the same row removed and re-added the same bot (no push) and the opening marker was never cleared. A completed pop now syncs the path, and a stale opening marker (no open behind it, or past the open deadline) is cleared so the row can always be opened again.
## 0.1.798

- **Bot avatars are acted by the authored routine engine** — every activity maps to a mood, and the mood is a spring-smoothed script of key poses: the body turns, tips, rolls, hops and squashes, the eyes blink, widen, narrow and glance about with a saccade lean over a shallow 3D seat, a jelly wobble follows the body's own motion, and quintic blends ease into a routine, out of it, and back to rest. Finished and failed turns play once and rest; Reduce Motion holds a single still expression for the mood. The classic faces and generated avatars share the same transforms and eye pose (the old hover greeting is gone).
## 0.1.797

- **A ⋯ button on the phone's chat header opens the chat actions drawer** — the same drawer the pill opens, matching the back chevron's glass circle on the right.

## 0.1.796

- **Host service 0.11.64 — browser Markdown fixes**: code fenced with tildes; indented bullets, numbered lists, block quotes and dividers with trailing spaces or tabs; optional closing hashes stripped from headings while leading `#` issue references stay literal; blank table headers when the delimiter width matches; unmatched or escaped backticks no longer join or swallow table cells; closing smart quotes stay out of link destinations; whitespace-only inline code is preserved.
- **Host service 0.11.64: a host-level `harness/omp/models.yml` is linked into every omp bot's agent directory** on prepare, so a model override reaches every bot without copying the file; a per-bot file is left alone.
- **Mac: a late conversation open no longer overwrites the unsent draft** for the bot selected since.
- **Sending claims the turn before the running-turn lookup**, so a double tap cannot put two messages into one turn.
- **A short iOS back-swipe that is held still no longer navigates back**: the flick speed expires after 100 ms without movement, so only the travel decides.
## 0.1.795

- **Composer drafts are kept per bot** — text is parked as you type (host + bot keyed) and put back when you return to that bot or relaunch; sending clears it.
- **Swipe back works from anywhere on a chat and follows the finger**: the custom recogniser (plus the left-edge one for the edge band) drives a percent-driven interactive pop with a slide animator — the chat moves right with the drag, the bot list slides in from the left with a dim, and release finishes the pop or springs back. The transcript's scroll pan waits for the swipe so scrolling still works.

## 0.1.788

- Browser Markdown renders list items marked with `+` as bullets.
- Browser Markdown keeps numbered lists separate from the preceding table when the first item contains a pipe.
- **Streaming text publishes on the display frame, not a timer.** A `FrameCoalescer` (CADisplayLink on iOS capped at 30 Hz; a common-mode one-shot timer on macOS) replaces the 40 ms `Task.sleep` beat, so a fast answer costs at most one layout per frame and the link pauses when idle.
- **Chat motion has a named scale.** `Motion` gains durations (0.06–0.3 s), spring presets, sand easing curves and anti-flicker hysteresis delays; a `duneAnimation` modifier applies the same Reduce-Motion gate everywhere the new curves are used.
- **The Mac chat header pill wears the platform glass** like the phone's (`.glassEffect` on 26+, material below), and its hover border uses the named duration.
- **The composer has one primary button.** Stop appears while a turn runs with an empty field; text turns it back to Send (which steers into the running turn). Press feedback scales to 92 %, the field's grow/shrink animates on the pane curve, and the slash-command popup is glass.
- **`duneGlass` takes a tint** for coloured glass surfaces, with the same material fallback below 26.
- **The phone's chat header is a real iOS 26 safe-area bar**, so the system extends its soft Liquid Glass scroll-edge effect under it: rows passing beneath the floating pill blur and fade at the top edge instead of colliding with the status bar. Below iOS 26 the header stays a plain overlay.

## 0.1.785

- **The chat header no longer fades the transcript behind it on macOS and iOS.** The gradient, blur mask and fade tail are removed from the Mac transcript, the phone screen and group chats, so messages scroll under the floating header controls at full strength.

## 0.1.784

- **Text under the chat header visibly blurs as it scrolls past the pill on macOS and iOS.** The blurred glass now keeps its backdrop blur at full strength through the 64 pt fade tail and eases it out only at the end, while the canvas wash alone fades rows toward the page colour. Previously the blur and the wash shared one mask, so the blur faded away and only dimmed, sharp text remained.

## 0.1.783

- **The chat header is tinted glass again on macOS and iOS, without hiding what passes under it.** A thin blur plus a dark canvas wash keeps text faintly visible through the header as it scrolls past the pill, then dissolves smoothly over a 64 pt tail; Increase Contrast strengthens the wash and Reduce Transparency falls back to an opaque canvas.

## 0.1.782

- **The native chat header fade is a true gradient on macOS and iOS.** The semi-transparent glass strip is replaced by the page colour dissolving smoothly to transparent over the controls and a 64 pt tail, so rows dim into the background instead of sitting under a lighter bar.

## 0.1.781

- **The native chat header glass is shorter and clearer on macOS and iOS.** The fade below the floating controls ends sooner, the material layer is attenuated, and the transcript remains recognizable through a lighter canvas tint; Increase Contrast keeps a distinct stronger wash, and Reduce Transparency keeps the opaque canvas fallback.

## 0.1.780

- The native chat header glass covers the iPhone status area, with a lighter canvas tint and a softer dissolve below the floating controls.

## 0.1.779

- **The chat header fades into glass on macOS and iOS.** The bot pill and a group chat's member
  strip float over the transcript on a native material layer that blurs and dissolves downward, so
  messages scroll under the header instead of stopping at a hard bar. The fade is decoration only —
  taps, drags and text selection pass through to the rows beneath it — and Reduce Transparency
  swaps the blur for the theme's canvas so the title stays legible.

## 0.1.778

- **Markdown reads as a document in every Library.** A `.md`/`.markdown` file opened from the Mac,
  iPhone or browser now draws headings, emphasis, lists, links, code and tables instead of a
  monospaced dump; ordinary text, JSON, CSV and source files stay monospaced.
- **The browser Library previews PDFs.** A PDF under 24 MB is embedded from a session-gated,
  bot-relative route. The route serves only a recognised `.pdf` with `application/pdf` and
  `nosniff`, and a non-PDF, malformed or oversize file is named rather than opened.

## 0.1.777

- **The Live Activity wears Dunebot on black.** The lock-screen card and VoiceOver label say Dunebot, with a black background and white text in both appearances.



## 0.1.775

- **Long turns track silence, not total duration.** The host keeps active sessions alive as updates arrive and retains a two-hour ceiling for a child that never stops talking.
- **Usage reflects the newest request.** The context gauge no longer adds a whole session's counters, and the web UI reads the same host value as the native apps.
- **Device removal clears the device's session and data consistently.**
- **Structured answer cards work across web, macOS and iOS.** The host validates blocks such as charts, tables and calculators before rendering them.

## 0.1.774

- **A streamed reply stays in view.** The transcript followed new text with one catch-up jump and
  ignored that jump's own result, so a final chunk could land under the composer while the reply was
  still arriving. It keeps following until the tail settles now, without a scroll per token.
- **Working notes fold into one line.** A turn's running commentary sits behind a **Working notes ·
  N updates** disclosure instead of pushing the answer down the transcript.
- **Long turns read better.** Bullet markers, code labels and running-state lines use the stronger
  tertiary ink rather than the dim one, and the phone's transcript scales with Dynamic Type.
- **The phone says what the reply is doing.** VoiceOver hears "working", "complete" or "waiting for
  your input" as it changes rather than one label that never updated.
- **The code block's copy button is thumb-sized on the phone** — a 44 × 44 point target.
- **Every card stops at a 720 point column.** Tool calls, approvals, drafts and gen-UI surfaces no
  longer stretch across a wide Mac window.

## 0.1.771

- **A bot's actions are one tap away on the phone.** The row's long press hid Bot settings, All
  sessions, Category, Previous conversations, pin and hide behind a gesture nobody discovers. A **⋯**
  on every row opens the same list.
- **The phone's header buttons are full target size.** The search, host, usage, settings and ＋
  buttons were 36 points wide; they are the 44-point touch target now.
- **The Mac header says "Working" and "Needs approval".** The bot's face still moves, but a state you
  have to decode now also has a word beside it.
- **"Providers" reads "Agent runtimes".** One sign-in per runtime, shared by every bot on this host —
  the settings tab, the phone's sign-in screen and the empty conversation all say that now.
- **First run offers the connect step to an owner who already has a host.** The setup flow ended with
  **Setup done**, which told a returning owner nothing; it ends with **Continue to connect**.
- **Revoking a device says what it does.** It drops that device's access to the host's bots and
  approvals, cannot be undone, and signing in again restores it.
- **Small text and controls stay usable.** iOS prose follows the system text-size setting; code copy
  and web pin actions have full-size touch targets. Semantic tertiary labels meet AA contrast across
  the palettes while decorative dim text stays subtle. Screen readers hear stream state changes
  without announcing token-by-token updates.
- **Long work reports stop repeating themselves.** Progress updates must add new information.
  Repeated progress is grouped into a collapsed, accessible working-notes row, and build results and
  artifact links appear once in the concise final reply.

## 0.1.770

- **One commentary bubble per turn.** The bot's running commentary became a new message every time
  it reached for a tool, so a working turn read as a stack of similar-looking bubbles. A turn keeps
  one commentary row now and appends to it; the answer that repeats those paragraphs does not print
  them a second time either.

## 0.1.769

- **The voice key rows line up.** Label and state are fixed columns and the buttons sit in a reserved
  slot, so every provider's field starts and ends at the same place. A row that offered **Remove**
  used to draw a shorter field than one that did not, which made the pane read as a staircase.
- **Every send names the device's timezone.** The app sends its IANA zone with each message, so a bot
  is told the owner's clock rather than the host's — an owner who travels reads times where they are.
  A host that predates the field treats it as optional.

## 0.1.768

- **An update no longer asks for the Mac's permissions again.** The app is signed with a local
  self-signed certificate instead of ad-hoc, so the designated requirement macOS matches a grant
  against is the same on every build: Accessibility, Screen Recording, Microphone and the rest stay
  granted until the app is uninstalled. `Tools/release/install_local_signing_identity.sh` creates
  the identity once per Mac; a host without it still builds ad-hoc and says so.
- **The speaking voice is chosen in Settings → Voice.** Under the provider that speaks there is a
  picker — ElevenLabs lists the account's own voices, OpenAI and Gemini their fixed catalogues
  (`GET /v1/settings/voice/voices`). The choice is kept with that provider, so switching which one
  speaks does not erase it. *Read aloud* on both apps speaks with it through
  `POST /v1/voice/synthesize` and falls back to the system voice when the host has no key; a
  message past the route's 4 000-character ceiling is read a paragraph at a time.
- **Screen capture works on macOS 27 again.** `computer.observe` takes its still with
  ScreenCaptureKit. The old CoreGraphics call answers nil (or blocks) even with Screen Recording
  granted there, which read as a missing permission and took the command channel down with it.
- **The launch lockup is larger on the Mac.** 420 points wide instead of 280.

## 0.1.766

- **Voice keys are set in the app now.** Settings → Chat gains a **Voice** section on the phone and in
  the Mac's Chat tab: which provider hears (Groq, OpenAI, Gemini) and which speaks (ElevenLabs,
  OpenAI, Gemini), plus one masked field per provider. The keys go to the host's own `.env` through
  `PUT /v1/settings/voice` — written at `0600`, preserving every other line, reloaded in the same
  request — so no restart and no shell are needed. The host answers *configured*, never a value, so a
  typed key is cleared on save and there is nothing on the phone to leak.
- **Gemini can speak.** It answers raw PCM, which the host wraps as `audio/wav`; both apps now accept
  either container from `/v1/voice/synthesize`. An OpenAI key drives one-shot speech
  (`gpt-4o-mini-transcribe`, `gpt-4o-mini-tts`) — the realtime `gpt-live` API is not what this relay
  does, and the pane says "speech to text and text to speech" instead of promising it.
- **Shortcuts and Siri on the iPhone.** Four actions, no setup: *List Bots*, *Open a Bot*, *Send a
  Message* (returns the turn id; the reply arrives as a banner) and *Talk to a Bot*, which opens the
  conversation and starts the hands-free loop. A locked phone cannot read the pairing yet, and the
  Mac does not publish these actions — both limits are documented.

## 0.1.764

- **The usage gauge is on the phone too.** The bot list's header gains the gauge the Mac has, beside
  the bell: what Codex and opencode have left this period, the reset time, and the host's sentence
  for a provider it cannot read. Opening it asks the host once — nothing here polls.
- **The host answers with real numbers.** Codex's allowances are read from each bot's own harness
  home (where the sessions actually live) instead of `$HOME/.codex` only, and the opencode Go plan's
  rolling, weekly and monthly windows come from its own usage route. A host running both providers
  no longer reports "no codex session" and "not signed in".

## 0.1.763

- **The usage pane answers.** Opening the gauge beside ＋ now draws a card per provider — or the
  host's sentence for why there is nothing to draw — instead of sitting on "Ask the host what is
  left". The popover read the window's model through the wrapper view, which never republished when
  that model changed, so it drew its first frame and never updated.

## 0.1.762

- **The Mac installs its Docker runtime too.** When no Docker is on the Mac, **This Mac** now offers
  **Docker Desktop**, **Colima** and **OrbStack** as three whole-row choices. Each is downloaded,
  installed and started by the app — a disk image copied into Applications, or Colima installed with
  Homebrew — and the window becomes one progress screen until Docker answers. No Terminal, no browser,
  no manually fetched `.dmg`.
- **The requirements are information, not gates.** Docker memory is no longer checked: the app says
  2 GB is recommended and starts anyway, including on a Docker VM with less. Linux containers, the
  architecture, free disk (about 3 GB) and port 8788 remain real blockers because the container
  cannot be created without them.
- **An empty bot list says how to make the first bot.** A host with no bots now reads: sign in to your
  preferred provider under **Settings → Providers**, then create your first bot from the **+** menu.
  The buttons that sent you to the host's web app are gone, on the Mac and on the phone.
- **Settings opens on the host.** The **Host** group is the first thing in the Mac's settings sidebar
  and in the phone's settings screen, with **Connection** as its first row — the panes a person opens
  to change where the app points come before the ones about bots that already exist.
- **A saved host can be renamed.** **Rename** on a saved host's row gives it the name you want to see
  in the list, the sidebar and the window; its address and its sign-in are untouched, and clearing
  the name puts the host's own name back.
- **Remove this host.** When the host is the container this Mac installed, Settings → Connection →
  **Remove this host** deletes everything the app put there in one press, after one confirmation: the
  container, the `dunebot-local-data` volume with its bots and account, and the cached image. There
  is no undo, and setting the host up again starts from nothing.
- **A usage pane in the Mac's header.** The new gauge button between the bell and the **+** opens what each provider has left: **Codex**'s rolling five-hour and weekly allowances, and **opencode**'s daily, weekly and monthly budgets, each with a ring, the percentage left and when it resets. The numbers are read on the host, where the provider logins are, so nothing is estimated; a provider that cannot report says why instead of showing zero.
- **The host version check finds host releases again.** The host read only the newest forty releases
  of the download feed, and a day of app builds pushed every `duned-v*` release off that page, so
  About said "no duned release in the feed" on a current host. It now reads on through the listing's
  pages until it finds one.

## 0.1.757

- **The Mac opens on Connect, and installs its host from that screen.** The commands page is gone
  from the Mac's onboarding: a fresh install lands on the one screen that asks where the host is.
  **This Mac** lists the requirements and, under them, a **Set up this Mac** button that pulls and
  starts the full container in one press. When Docker is installed but not running, the same card
  offers **Open Docker Desktop** and **Check again** instead of only a sentence.
- **The first account is made in the app.** When the local host reports no account (`/setup` is
  still the wizard), the connect button becomes **Create account & connect**: the username and
  password typed above go through `POST /v1/account/login`, which creates the first account because
  the local container sets `DUNED_ACCOUNT_BOOTSTRAP=1`. No terminal, no browser, no copy-paste.
  Returning hosts and remote hosts keep **Connect**.
- **Another machine keeps its instructions, folded away.** Choosing it still shows the address form
  and that host's `/setup` link; the one-time compose command moved into a collapsed **Setting up a
  host on that machine** disclosure rather than a page of its own.

## 0.1.756

- **The Mac host is the full container.** **This Mac** no longer downloads a bare `duned` binary —
  it pulls and runs `ghcr.io/macblizzard/dunebot:full`, the same image a Linux host runs. Inside it:
  duned, the four harnesses (`opencode`, `omp`, `codex` + `codex-acp`, `dsh`), the Xvfb/x11vnc bot
  desktop and the Chromium the bots drive over CDP. The Mac host is therefore not a reduced host, the
  bot computer and bot browser work on it, and Settings → Harness → Update works because inside the
  container this is a Linux host. One container `dunebot-local`, `--restart unless-stopped`,
  published on `127.0.0.1:8788` only, state in the `dunebot-local-data` volume. No administrator
  password.

- **Setup refuses before it downloads.** Before pulling 1.1 GB the app checks the runtime: Docker CLI
  present (including Docker Desktop's and Homebrew's locations, which a Finder-launched app does not
  get on PATH), the daemon answering, Linux containers, an arm64/amd64 runtime, at least 2 GB of
  Docker memory, about 4 GB of free disk, and port 8788 free. Each failure is a sentence naming what
  to change, and the same requirements are listed on the card before the press. `setup/install-container.sh`
  now states and checks the same list on Linux.

- **0.1.755's bare LaunchAgent host is retired.** If a Mac already ran it, the new install stops the
  old agent and removes its plist before starting the container, so the two cannot fight over 8788.
  Its state directory is left where it is.

## 0.1.755

- **The Mac app can install the host on the Mac.** The sign-in screen (fresh install and
  Settings → Connection → Add a host) now opens with one question — **This Mac** or **Another
  machine** — instead of assuming a host already exists somewhere. **This Mac** offers to install
  `duned` locally: it downloads the published `duned-darwin-arm64` / `duned-darwin-x86_64` asset
  from the newest `duned-v*` release, checks it against the release's `SHA256SUMS` (a mismatch
  installs nothing), and starts it as a per-user LaunchAgent with its state under
  `~/Library/Application Support/Dunebot/Host`. No administrator password, no Docker, no terminal,
  and nothing outside the home folder. The host listens on loopback (`127.0.0.1:8788`) like a Linux
  install; publishing it to the tailnet stays a separate `tailscale serve` decision.

  The login itself is unchanged and still the only door: the local address goes through the same
  `/v1/account/login` call as a remote one. On a host with no account yet, the username and password
  typed there create its first account — the host allows that only from loopback, which is exactly
  what this is.

## 0.1.754

- **A picture in the chat no longer re-decodes on every frame (Mac).** A transcript row's body is
  rebuilt about 25 times a second while a turn streams, and the row built a full-size `NSImage` from
  the attachment's bytes in that body. Nothing decodes at the initialiser: the work lands in
  SwiftUI's image preparation, which the next transaction then waits on — so one 1170×2532 screenshot
  in the conversation pinned the main thread and held the app near 100 % CPU for the whole turn
  (sampled 2026-12-07: `_SwiftUIProxyImage finish` blocked, PNG decode on the prepare-image queues).
  Thumbnails now decode once per attachment, downsampled to the box they are drawn in, and are
  cached; the original bytes are still what a press opens. The composer's attachment strip and the
  `@image:` reference rows (both platforms) use the same cache.

- **The Live Activity draws the face most bots actually wear.** The card carried only a *drawn*
  avatar, and the host's `bot_icons` document can hold none at all — every bot then wears the
  classic `#RRGGBB::shape_N` face, which is exactly what the roster and the chat header draw. Those
  bots got the phase's checkmark on the Lock Screen and in the island. The activity now carries the
  classic face too, already resolved through `BotAvatarIdentity` (the app's own body/colour choice),
  and the extension draws it from the same `BotAvatarShape` / `BotAvatarGeometry` files the app uses.
  Precedence is the app's: drawn definition, classic face, then the symbol.

## 0.1.753

- **The Live Activity wears the bot's face everywhere.** The card and the expanded island already
  drew the bot's own avatar, but the compact pill and the minimal slot drew a generic glyph — the
  two surfaces that are visible without expanding. All five presentations now use the same
  `DuneTurnAvatar`. The face also travels in every activity update, not only the attributes, so a
  card kept from an earlier turn (or requested before the avatar map loaded) still gets its face.

- **Settings → Chat: Disable reasoning.** One host-wide switch (`duned` 0.11.23) that turns the
  model's thinking off before it answers, for every bot. `omp` gets its own `--thinking off` at
  spawn, and any harness that advertises a `thought_level` option is set to `off` on each turn —
  including a warm session, which is why a change also closes the parked children. A harness that
  advertises no off value (opencode's `effort` for a reasoning model) keeps its own thinking; the
  switch does not pretend a level is "off". The toggle is drawn on both apps and reads the host's
  answer, so two devices cannot disagree.

## 0.1.752

- **The context counter is the request again, not the conversation's lifetime spend.** The turn's
  final frame carries both: `context_used` / `context_max` (the request and the window) and the
  session totals (the spend). The decoder read only the spend, so every finished turn wrote the
  running total into the composer's gauge — a chat that had spent 43M tokens read `over 1M` beside a
  1M window. The gauge now takes the frame's own pair, the spend stays in the tooltip, and the row
  reads what the engine was actually handed, e.g. `10.3k/1M`.

- **A window the engine never states now comes from the driver's own answer.** `duned` 0.11.22 reads
  the per-model `context` the driver already cached (`models.cache.json`) when the registry does not
  name a window, so a fresh open shows `10.3k/1M` instead of a count with no denominator — on the
  apps and on the web page.

## 0.1.751

- **The bot list scrolls without a face moving in every row.** Idle rows on the Mac were drifting
  on the list's shared 3 Hz clock, and the phone kept its selected row's face animating whatever it
  was doing — always-on motion inside the list being scrolled. Both lists now draw an idle face at
  rest; a bot that is actually working still moves, and the pointer still wakes the row under it.

- **Every state word counts its turn.** `Working`, `Writing`, `Running …` now carry the turn's
  duration beside them — `working (00:04:12)` in the roster and in the chat's status line — and the
  clock keeps running across every state the turn passes through, instead of restarting with each
  word. It stops at the turn's end, and it is anchored to the host's own `started_at` when the app
  attaches to a turn already in flight, so a reconnect does not reset it.

## 0.1.750

- **The host row proves it checked.** On a host whose answer has not changed, pressing **Check now**
  left the line exactly as it was, so the button looked dead. A finished press now leaves
  *checked 23:41* under the line, even when the answer is the same one.

- **A host that updates outside the app says what to do.** When a newer host build is out but the
  host cannot replace its own binary, the row and its tooltip now say to update its container or
  service, instead of only "this host does not update itself".

## 0.1.749

- **The app talks to the host, and only the host.** The separate agent engine is gone: the bot list,
  conversations, routines, backups and the bot's own screen all come from the DuneBot host over one
  connection, so a host running entirely in a container works with the app exactly like any other.

- **A tool row keeps its name.** While a tool ran, its row briefly lost the name the driver had
  already given it; it now keeps the title from the call itself.

## 0.1.748

- **The sidebar ＋ answers every part of its square.** It is drawn in SwiftUI but its press was
  resolved by a borderless menu's cell through the title rect, so the middle of the square was dead
  while the corners worked — and the menu's own highlight fought the drawn fill. One transparent
  view over the drawing is now the target for every pixel and reports both crossings itself; the
  menu is a real `NSMenu` popped at the press, which owns the mouse-up the way a menu button does.

- **At rest the ＋ is a glyph, not a filled box.** A resting `control` fill on the dark panel read
  as a permanently hovered button, and the hover it looked stuck in was a separate fault: the
  tracking area's exit could be lost to the scroll view, leaving it bright after one pass. Hover now
  adds the fill, the hairline and the full-ink glyph together, and removes all three on the way out,
  when the window resigns, and when a menu opens over it.

## 0.1.747

- **A cold start no longer needs a force-quit to find the host.** The phone's first pass can run
  before its own network (or a VPN's routes) is usable, and when both the health probe and the
  socket failed the app reported "not connected", never asked for the bot list, and stayed that way
  until it was closed and reopened. It still reports the failure at once, but now keeps asking for a
  bounded minute and finishes the launch when the host answers; an explicit Disconnect stops the
  retry. A host with no relay reports health's failure instead of sitting at "connecting", and a
  cold start's own pass and a foreground return now share one attempt.

- **A pinned bot's row opens, and its menu says Unpin.** The Mac's right-click menu was drawn from
  the row's previous render, so a bot just pinned still offered "Pin to top" — pressing it unpinned
  the bot. The row is now re-identified whenever a fact its menu draws changes, so the menu reads
  the pin the bot has. A bot selected while its conversation never opened (a launch against a host
  that was not up yet) can be reopened from its row instead of looking dead.

## 0.1.746

- **A bot's reply is paragraphs, not a wall.** An agent that narrates while it works sends one
  assistant message per paragraph, and the turn glued them together (`…the brief.Scrape
  finished…`). A new assistant message now starts a paragraph in both the stream and the stored
  row, and the host's always-applied rule asks for a short, chat-shaped answer: result first,
  blank lines between paragraphs, bullets for steps, milestones only.

- **A tool call in flight is work, not silence.** A turn that was running a build or a test run said
  nothing for as long as the tool took, and the silence window read that as a wedged harness: the
  turn was cancelled with `Stopped after 53m30s: harness_stalled: no output for 600s` in the middle of
  the work. An open tool call now suppresses the window; the two-hour ceiling still bounds a tool
  that never returns.

- **Coming back to a bot that is still answering shows the turn.** Switching to another bot and
  back re-dialled the event stream with a `Last-Event-ID` the daemon's 256-frame ring had already
  rolled past, and the app only ever used `GET …/turn` to *clear* a badge, never to restore one — so
  the pane sat blank, with no thinking badge and no words, until the next live frame arrived (which
  for a long tool call is minutes). The daemon now keeps the running turn and the words it has said
  outside the ring, re-issues it as `turn.resumed` on such a gap, and reports it from `GET …/turn`;
  the app seeds the badge and the text from that read.

- **A failed harness check quotes what the CLI actually said.** When a driver refused a login, the
  answer could come back with only "did not answer the ACP handshake" and none of the CLI's own
  last words: the host read the stderr tail the moment the pipe closed, before the reader task had
  run. The tail is now read after the drain finishes, so the explanation arrives with the failure.

## 0.1.745

- **The sender's copy of a bot-to-bot message names the bot it was sent to.** The card in Cody's
  chat drew `Message to Cody` next to the route line `Cody → Anika` — the header used the sender for
  an outgoing row. It now names the recipient (the receiver's chat still reads `Message from Cody`),
  so the header, the route and `Anika answered` agree.

- **Stopping a turn never reports a harness failure.** A cancel ends a turn by stopping its
  harness, and the child's close used to be published as `error: harness_closed` next to the
  cancel — an app could draw a failure the owner did not have. A close that arrives once the cancel
  is set is the cancel landing: the turn still ends `cancelled`, with whatever it had said.
- **A resumed conversation no longer starts its new answer with an old one.** ACP's `session/load`
  streams the whole conversation back as `session/update` notifications and only then answers. The
  turn loop read those frames as its own output, so the first turn after an idle child was respawned
  opened its reply row — and painted its `message.delta`s — with the previous answer, and a steer
  inherited that text as its first segment. The host now drops what the replay left on the event
  channel once the load reply arrives, before the prompt is written.
- **A send while a turn is running is not refused for being busy.** `POST /v1/bots/{bot}/messages`
  now joins the live turn instead of answering `409 turn_running`: into the session where the driver
  steers, or onto the host's queue (`202 {queued, position}`) where it does not, with the owner's row
  written at once and fired as the next turn when this one ends. The explicit steer route is the same
  hand-off, so a send and a correction cannot disagree. The one refusal left is the queue's own
  bound: past `MAX_QUEUED` waiting messages a send answers `429 queue_full` with the position it
  would have taken.
- **A turn has a wall-clock ceiling that activity cannot postpone.** `DUNE_HARNESS_TURN_CEILING`
  (default 3600 s) ends a turn that has run that long, however chatty it is — `wait`/job-widget
  traffic restarts the silence window and can no longer keep a turn alive forever. Expiry runs the
  ordinary cancel ladder (so the turn's background jobs die with its process group), publishes
  `error` with code `turn_ceiling` and a sentence the app can show, leaves the bot idle, and lets a
  queued message fire next.
- **A mid-turn message no longer ends the turn it joins as "cancelled".** omp's steering ends the
  interrupted `session/prompt` with `stopReason: cancelled` and answers the correction as the real
  continuation. The host used to drop that reply and wait only on the interrupted one, so any send
  into a running omp turn (the composer, a bot-to-bot delivery) produced `⚠ Cancelled after …` with
  the corrected work running orphaned. The turn now adopts the correction's own reply, keeps its
  words in the same turn and transcript segment order, and reports the stop reason that actually
  ended it.
- **A bot-to-bot message to a harness bot is delivered as a real turn, drawn as a bot message.**
  `POST /v1/bots/{bot}/message` resolves the target's conversation from `conversations` (not the
  legacy `bot_sessions` pointer the harness never writes), runs the same turn as the composer, and
  stores the exchange as structured rows: `in` on the receiver with `bot_from`/`bot_text`, `out` on
  the sender with the answer in `bot_reply`. The agent still reads the labelled sentence; both chats
  draw the sender's face and `Message from <Name>` over the bare words. `ask` uses the same path.
## 0.1.744

- **A message you send while the bot is working now reaches it.** 0.1.743 tried to turn the host's
  `409 turn_running` into a steer, but it read the turn id from the panel's own cache — and the case
  that produces the 409 is exactly the panel having just re-opened and forgotten the turn, so the id
  was empty and the composer still showed *the bot is already answering a turn*. It now asks
  `GET /v1/bots/{bot}/turn` for the turn the host is answering and steers into that.

## 0.1.743

- **Your own message now scrolls into view when you send it.** A new message could be drawn under
  the floating composer with nothing to bring it up: the transcript only followed content when it was
  already within a hair of the bottom, and the send-time jump was switched off. Sending a message now
  always lands the conversation on it, and the answer under it, whatever the reading position was.
- **A steer lands in a turn that is busy, not only an idle one.** The turn's control tick was rebuilt
  on every loop pass, so a turn that was streaming faster than the tick starved every check in it:
  the correction timed out after 5 s ("it was not recorded"), and Stop and the silence window were
  just as starved. One ticker per turn now runs whatever the driver is doing. A control tick measured
  against a driver that streams every 20 ms pins it.
- **A refused send into a running turn becomes a correction.** When the panel forgot a turn was
  running (a pane re-open, a restored conversation), the words went out as a second prompt and came
  back `the bot is already answering a turn`. The client now asks the host which turn it is answering
  and hands the words to the steer route, so the message lands instead of an error.
- **A screenshot with spaces in its name no longer draws as "Unavailable — not on the host".** The
  host stored a Mac screenshot's name verbatim (`Screenshot 2026-12-04 at 18.05.19.jpg`) while the
  `@image:` reference it is written into is whitespace-delimited, so the name was cut at its first
  space and the app asked for a file that could not exist. Whitespace becomes `-` at upload, so every
  new attachment resolves; the bytes were never the problem.

## 0.1.742

- **A routine in a named timezone now fires at the right hour.** `0 9` with `Europe/Berlin` is 08:00
  UTC in December and 07:00 UTC in July — the host reads real timezone transitions instead of
  quietly treating your zone as UTC. A zone this host cannot resolve is refused with its name, never
  run at the wrong hour.
- **A busy bot no longer loses its routine for the day.** If the bot is mid-turn when a routine is
  due, the fire is queued and runs once when the turn ends (up to 30 minutes), recorded as `late`
  with how long it waited. Past the window it is recorded as skipped, with a sentence — never a
  silent 24-hour jump.
- **The "thinking" badge stops lying.** `live` (a warm harness process sitting idle) is no longer
  drawn as "answering": the badge follows the host's turn registry, and a reconnect or a roll-past of
  the event ring re-learns that the turn is over instead of leaving the spinner on.

## 0.1.740

- **You can see bot-to-bot messages.** A message between two bots is now its own row in *both*
  chats — the other bot's face, its name, `Aria → Cody`, the words, and the reply when it comes — so
  you never have to ask a bot whether something arrived.
- **The transcript stops flickering while a reply streams.** The growth follower answered every
  height change with a four-pass jump, which at streaming speed was tens of corrections a second.
  One follow is in flight now, and a chunk that arrives during it is swallowed.
- **Stop actually stops.** It addresses the bot rather than a turn id, and walks a real ladder —
  `session/cancel`, the cancel flag, SIGTERM to the process group, 5 s, SIGKILL — so a harness that
  is mid-tool-call still ends.
- **A shared file opens in the Library's right-hand pane**, not in a window over it. Double click
  hands it to its usual app.

## 0.1.738

- **The group chat is back, and the host no longer pretends to have an engine.** Rooms are the host's
  own, with no branch and no probe: the wrong "an engine is here" answer is what made every room
  vanish from both apps while its messages sat safely in the database.
- **Any file in the Library opens in place.** Tap a row on the Mac or the iPhone and the file is
  drawn in the app — images, text, Markdown, CSV, PDF — with Download beside it. The phone's Library
  now lists the files at all; it was waiting on an empty workspace before it asked the host.
- **Cards stop at a readable width.** A block card is capped at 720 pt instead of stretching with the
  window, and tables scroll inside the card rather than widening it.

## 0.1.737

- **A bot's shared files are in its Library.** Every bot's Library now lists the files it shared with
  you — name, size, date, Download, Copy link and a confirmed Delete — on the Mac, the iPhone and the
  browser. The separate Files screen is gone; there is one place for them.
- **Cards render again.** A card the bot wrote resolved to "Card not available" on any host that runs
  its own bots, because the host looked the conversation up in the wrong database. Fixed, so approval,
  task, draft-email and infographic cards draw as they should.
- **File links work from any device.** A link is now built on the host's own public address instead of
  the loopback address a bot calls the host on. If no public address is set, the host says so instead
  of handing you a link your phone cannot open.
- **One approval mode for every harness.** Asking always, or approving always, now applies host-wide:
  the mode was saved but never read by a turn. The pane says "Applies to all N bots on this host".

## 0.1.737

- **Shared files live in the bot's Library now.** The Library pane each app already opens from a bot
  carries a "Files <bot> shared with you" section — name, size, date, Download, Copy link, and Delete
  behind a confirm — read from `GET /v1/files?bot=`. Settings no longer carries a second list of the
  same files, and the browser's bot Library page does the same; `/app/files` now redirects to the
  bot list.

## 0.1.736

- **Bots can hand you files, and the link actually downloads.** A bot saves a file on the host and
  replies with a file card plus a signed link that opens on your phone or Mac without a login. Links
  last seven days, resume if the connection drops, and the card shows the name and size.
- **A revoked device can be removed for good.** Remove now deletes the device's record, its sessions,
  its uploads and its push targets instead of quietly doing nothing, a live device is refused until
  you revoke it, and the list shows what the host actually has rather than piling up old rows.
- **Settings says what happened, not how the host works.** The long explanatory paragraphs are gone
  from the bot, harness, provider and computer panes; errors, warnings and "Saved" stay.
- **Harness rows state their version once and offer an update where one exists.** A harness that is
  in step with the host no longer claims an update; every harness can be updated from here, binaries
  included.

## 0.1.734

- **The bots say what they are doing.** The state word beside a bot is now earned from the work in
  front of it — Thinking, Reading, Writing, Running code, Searching, Analysing, Working, Using the
  computer, Waiting for you, Blocked, Done — instead of one generic word for everything.
- **A group chat shows up on the Mac too.** The room list was skipped on any host without an engine,
  a leftover from when rooms lived on the relay; the phone listed the room and the Mac did not. A
  direct host answers its rooms over HTTP, so the app asks.
- Both apps gained the new state words as faces, in the roster badge and in the Live Activity.

## 0.1.733

- **A launch no longer spends five retries on a socket that cannot exist.** The host already answers
  `ws: false` on `/v1/health` when it runs its own bots, but the app dialled the relay anyway and
  walked the whole backoff ladder before falling back to HTTP — the reconnect storm in the log, and
  part of why the first screen took a while to arrive. It asks first now, and a `false` stops the
  ladder before it starts.

## 0.1.732

- **One number for a version.** Version and build no longer differ by one — 0.1.732 *is* build 732,
  and the patch is the only counter anybody bumps. The About row and the log header show the
  version alone, so nothing on screen disagrees with itself.
- **The folded sidebar's floor fits.** Three controls across a 72 pt strip pushed the unfold button
  past the rail's edge, where half of it was clipped; the floor stacks in the folded strip now.
- **The web app has one sidebar button, not two.** The chat header carried a second copy of the same
  glyph beside the bot pill; the drawer opens from the composer row at the bottom now, which is the
  one the owner was already using.
- **A bot backup can be chosen even when it has no file extension.** Importing from Files greyed out
  any file that was not `.json` or `.zip`, so an export saved as a bare name could not be picked at
  all and the import never started — the picker accepted only those two types. It offers any file
  now; the host still decides whether the bytes are a backup and says so plainly when they are not.
- **The import path itself works on a host that runs its own bots.** Three faults sat behind one
  another: only this product's own `kind` was accepted (the fork this product grew from writes the
  same document under another name), the bots were written into the engine's profile folder rather
  than the roster's, and no bot was given the binding the roster filters on. An import now lands
  bots you can see and a turn can start.

## 0.1.731

- **Importing a Hermey export now lands bots you can see.** Three faults made one import a no-op:
  the kind check named one product's document, the root was `<engine home>/profiles` even on a host
  that keeps its bots in `bots/`, and every bot the import called "created" was written without the
  `harness/binding.json` the roster reads. So a 17-bot export answered "created" seventeen times and
  left the bot list unchanged. A backup of either product's shape is now read, the root follows the
  host's layout, and a created bot is bound and prepared exactly as `POST /v1/bots` would bind one —
  so it is in `GET /v1/bots` and can start a turn straight away. A bot that already exists keeps its
  own binding, and a preview no longer promises a restart that creating a bot does not need.
- **Group chat works on a host with no engine.** A host installed from `dunebot.app/install` runs the
  bots itself, but every room route in `duned` still asked the engine's `groups.*` verbs — so
  creating a room answered `502 engine unreachable: … Connection refused` and the whole feature was
  dead there. A direct host now owns its rooms: the roster and the log live in `bridge.db` (schema 5),
  a send appends the owner's line and then asks each member's harness for one turn in roster order
  (bounded at 90 s, with a failure written into the room as a system line naming the bot), and a
  disband hides the room without shredding its log. An engine host keeps translating exactly as
  before — the branch is the same question `/v1/categories` asks.
- **Settings -> Desktop, on both apps.** One section says what this host actually has: the **bot
  computer** (probed — `Xvfb`, `x11vnc` and `chromium` on this host's PATH) and the optional
  **agent desktop** (the glibc sidecar that lets a bot address native apps by element instead of by
  pixel), plus the installer's own command to turn the second one on or off, with a Copy button. The
  commands come from the host (`GET /v1/desktop`), not from a Swift literal, so a flag rename cannot
  leave the apps quoting a command that no longer exists.
- **The web page's sidebar toggle works.** Its form sent `folded` while the route compares against
  `collapsed`, so every press wrote the cookie back to open and nothing moved; the existing test
  posted the right value itself and could not see it. A browser-level test now reads the value out of
  the page it serves.
- **A settings row wraps.** The palette list is eight radios wide and sat in a `flex: none` control,
  which squeezed the sentence beside it to one word per line. The row wraps, the text keeps a floor,
  and the palette list takes its own line.
- **The composer's `+` opens the picker.** It was a link to the attachments page, so choosing a file
  meant leaving the conversation; it is a label over a hidden file input now, the upload posts from
  where the file was chosen, and it returns there — through the same guard the sign-in redirect uses.
- **The header stops printing the machine id.** A twelve-hex string beside the product name reads as
  a version or a badge; the rail draws the name the owner set, and the id lives in Settings -> Host
  name, where two hosts can be told apart.
- **Blocks: a catalogue, a field-level validator and six recipes.** 36 block types with prose, a
  machine-checked required-field list and a valid example each (`GET /v1/blocks/catalog`), one
  validator behind both the pre-check and the compose path (`POST /v1/blocks/validate` returns
  `{ok, problems:[{path, kind, field, message}]}`, and a refusal names what the bot wrote), and six
  named recipes (`GET /v1/blocks/recipes`).
- **A desktop sidecar, opt-in.** `--with-agent-desktop` on the installer adds one container
  (`desktopd`: Xvfb, openbox, Chromium, `agent-desktop`) on its own network with one token and no
  published port; `/v1/bots/{bot}/desktop/*` proxy to it and answer a named 503 without it. The bot
  computer itself ships in the image and is unaffected.
- **The host can update itself again.** The release feed is read anonymously, and this repository is
  private, so the check was a 404 everywhere; the binaries now live in the public releases repo,
  mirrored by a tool that reads the feed back before it claims success, and `setup/install.sh` names
  the same place.


## 0.1.725

- **The web page is the Mac's window.** Phase 3 gives the composer one row in one card — attach, the
  model pill (`provider/model`, else the driver), the field, the gauge and the send arrow — at
  `Geometry.composerHeight` with `radiusComposer`, the 32 pt control circles and `chatBodyMacOS` on
  `chatLineMacOS`; the gauge is `used/window` inside the composer, and Enter sends while Shift+Enter
  breaks the line. Phase 4 gives the transcript the Mac's shape: the answer is the page's text with
  no bubble, the owner's message is a bubble, every row has Copy and Reply, and a body past
  `TranscriptClamp`'s fifty lines / four thousand characters / forty spans folds behind
  "Show full message · N more lines". The page draws from one set of tokens, so its theme is the
  desktop's rather than a second palette.
- **The web page wears the apps' eight themes.** Midnight, Graphite, Parchment, Gruvbox,
  Tokyo Night, Catppuccin, Dracula and Nord, in the catalogue's order and defaulting to
  Midnight. `Theme.swift` stays the source: `Tools/release/web_tokens.py` derives every
  colour role from each `ThemePalette.make(...)` call, so no hex is typed twice. The choice
  is device-local in a `dunebot.theme` cookie, Settings → Appearance lists the same eight
  names, and an unknown id falls back to Midnight.
- **The composer pill names the real model.** It printed the literal `Model` for a host bot that has
  a model, because three silences in a row (the engine roster's empty bot, a catalogue with no
  settled default, a roster driver not yet fetched) all reached the word. The pill now reads
  `GET /v1/bots/{bot}` — the route the Model sheet saves through — first, then the roster mirror,
  then the catalogue default, then the driver.
- **Settings lists every pane the Mac's window has**, each row a route that performs it or a disabled
  control with the reason in its title; `Tests/test_web_settings.py` reads the pane list out of
  `MacSettingsView.swift`, so a pane added on the Mac fails the web test until the page names it.

## 0.1.722

- **A new bot starts from your default soul.** The text in Bots → "What a new bot starts from" is
  written as that bot's own `SOUL.md` at creation; existing bots keep theirs.
- **Sending while the bot works steers it.** No more steer-or-send-next question: your message goes in
  as a correction, and only a harness that cannot steer offers the fallback.
- **Codex actually runs in the container.** Its shim was copied instead of linked, so it resolved
  nothing and every login printed no link or code; the build now probes `codex --version` and
  `codex-acp --version`, and device login prints its link and code.
- **omp offers OpenCode Go**, written into its `models.yml` with the documented base URL.
- **The browser and the apps share one conversation.** The web page pages the same transcript the
  apps read, sending goes through the turn writer, and an old web-only log is imported once.

## 0.1.720

- **Three harnesses.** A bot runs on OpenCode, OhMyPi (`omp`) or Codex; each has one login shape in
  Providers — a provider picker for the first two, a ChatGPT device login (link + code) or an
  `OPENAI_API_KEY` for Codex — and the host keeps the credential once, linked into every bot.
- **The bot has a computer.** A real desktop (window manager, panel, file manager, wallpaper) with a
  Chromium the bot drives over the host's own CDP routes: navigate, screenshot, click, type, keys,
  evaluate, tabs. Password fields are filled by the host from the vault — the value never reaches
  the bot, the request, the log or the conversation.
- **Warm sessions.** A cold harness child cost 13–15 s before the prompt even left the host. A parked
  session sends it in 0 ms, and the first token lands in 1.5–5.5 s.
- **Blocks.** 36 block types the host validates and both apps draw, plus the `agent-blocks` skill.
- **Host routines** with a scheduler that wakes at the next due time instead of on a fixed tick.
- **Bots that can't be seen are fixed:** categories, skills and MCP are host-owned facts, so a bot on
  a host with no engine still lists them.
- The composer row shows only the session's context against its window (`263k/1M`).

All notable changes to Dunebot are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions are the app's build versions.

Each release's section may carry both its release notes and the per-change entries
recorded as the work landed; entries before 0.1.610 were given their version headings
from the repository's history and the published release pages.

## [Unreleased]

- **A long turn is no longer cancelled at ten minutes.** The harness clock measured the *length* of a
  turn — 600 s, then `session/cancel` — so a routine, a build or a research pass was thrown away
  mid-flight while the bot was still working. It measures **silence** now: every `session/update` the
  agent sends restarts the window (600 s, `DUNE_HARNESS_TURN_TIMEOUT`), `session/prompt` is sent with
  no clock of its own, and the row says what happened — *no output for 600s; sent `session/cancel`*.
  A whole-turn backstop remains for a child that never stops talking (`DUNE_TURN_CEILING_SECS`, two
  hours), and it names itself as a ceiling rather than pretending the agent timed out.
- **The context gauge is the newest request, never a session total.** It read `9.5M/1M` because
  opencode's ACP adapter reports `usage_update.used` as the sum of every token counter of the message,
  cache reads included; the host took it as the request's occupancy. A figure larger than the window
  it names cannot be an occupancy, so it is differenced against the previous figure for that session
  (the first report of a session is dropped rather than drawn), and a number that genuinely exceeds
  the window is drawn **at limit** — `over 1M` — with the true pair in the tooltip. The web page now
  reads the same host field the apps do instead of adding the turn's answer to its prompt.
- **Remove on the device list now forgets the device.** `DELETE /v1/devices/{id}/revoked` was a
  device-only row delete, and a signed-in phone — whose whole device list is the *sessions* list —
  had no second step at all, so eleven rows sat on screen with a **Remove** button that could only
  refuse. Both kinds of row are now forgotten properly: the record, its session, its uploaded files
  and its banner target go in one transaction, and any access token still held for it in memory goes
  with them. A live device is refused with the sentence that names Revoke, and an unknown id is a
  404 that names it. `DELETE /v1/devices/{id}` stopped answering 200 to any id it was handed: it
  reports `revoked: true` for the session it revoked and the `devices` row as it now stands. Both
  panes replace their rows with each reading of the host's list instead of merging into them, and a
  refusal is printed beside the row it was pressed on.
- **An answer can be drawn as blocks — charts, tables, calculators — on every surface.** A reply can
  carry a `blocks` card instead of a paragraph: the bot writes `cards/<id>.json`, the marker line
  names it, and the Mac, the iPhone and the web page each draw it. The host validates the document on
  arrival against the type table in `docs/BLOCKS.md` — an unknown type, a count or a title over its
  cap, a number that is a string, HTML in a text field, a formula outside the closed grammar — and
  refuses with **one sentence naming the block and the rule** (`block 3 has no type this host draws
  (…)`) instead of drawing something wrong. The web page gets its first block renderer
  (`duned/assets/web/blocks.js`, SVG and CSS, no build step) with a formula evaluator, so a
  `calculator` moves when you drag a slider and `actions`/`tiles`/`form` send through the composer's
  own route. The new bundled `agent-blocks` skill tells a bot when to reach for a block list, how to
  write the card, and that its numbers may only come from a tool or the owner. Golden documents live
  in `fixtures/blocks/`, one per type plus a refusal manifest that both renderers are checked against.
- **A bot's answer can be drawn as blocks, on both apps.** The 36 block types `docs/BLOCKS.md`
  defines now decode and draw on the Mac and the iPhone from one renderer
  (`Sources/DuneCards/BlocksView.swift`, reached through `CardView`): the containers, eight chart
  kinds drawn with `Path` and no charting dependency, a table with a highlighted row or column,
  KPIs with sparklines, a heatmap, a progress bar, a streak, a timeline, a flow, a walkthrough,
  layers, flip cards, a tick list, a form, a calculator and a simulator — with the twelve atoms
  around them. `actions`, `tiles`, `form` and `checklist` send through the card's own action path,
  and draw as text on a surface that cannot send. A block type a build does not know is drawn as a
  readable line carrying its raw JSON — never dropped, never a crash — and the calculator/simulator
  grammar is the spec's closed one, pinned by a corpus (`fixtures/blocks/formulas.json`) the web
  page is checked against too.
- **Oh My Pi (`omp`) is a harness now, not a placeholder row.** The Providers panel listed `omp` with
  `/data/harness/omp/auth.json` — a file it never reads — and one sentence saying there was nowhere to
  put a login. It is now a real driver beside `opencode`: `omp acp` over stdio through the same ACP
  client, `OMP_BIN` naming the binary when it is not on `PATH`, and `PI_CODING_AGENT_DIR` pointing at
  the bot's own agent directory (`.omp/agent`) so config, credential store and skills are per-bot and
  owner-only. A bot bound to `omp` runs a turn end to end, and a pinned model rides the argv as
  `omp acp --model provider/model` — `session/new` reports it back as the session's model.
- **The `omp` row says what `omp` really reads.** No invented credential file: its logins live in
  `<agent dir>/agent.db` (written by `omp login <provider>`) and in provider environment variables
  (`ANTHROPIC_API_KEY`, …), and a custom provider may pin an `apiKey` in `<agent dir>/models.yml`. The
  row prints those paths with whether each exists, each variable with whether it is set, and the login
  command with the agent directory made explicit — presence only, never a value. The key itself goes
  in through the CLI's own importer (`omp auth import -`), because writing `agent.db` from here would
  mean inventing its encrypted schema, and one host-level copy at `harness/omp/agent.db` is linked
  into every bot's agent directory so one login serves every bot.
- **The model picker learns `omp`'s own list.** `model_catalogue` runs `omp models --json` (its
  machine-readable mode), keeps only `kind: "chat"` entries, uses `provider/id` as the id a binding
  stores, and takes each model's `contextWindow` as the composer's denominator. Cached at
  `harness/omp/models.cache.json` and warmed at boot like every other driver; `source: driver-cli`.
  With no usable credential the answer is an **empty list and `omp`'s own sentence**, never OpenCode's
  built-in stub.
- **The Agents pane installs skills where `omp` looks.** `omp`'s `native` provider reads
  `<agent dir>/skills`; its Claude provider reads `.claude/skills` only at a *project* root, so the
  old hard-coded path would have been invisible to it. The driver table now carries `skills_dir`
  (`opencode`: `.claude/skills`, `omp`: `.omp/agent/skills`) and `bot_skills.rs`, the bundled-skill
  install and the Computer tab all ask it.
- **`Dockerfile.full` bakes `omp` in, and the slim image is untouched.** The extra layer is the
  upstream *musl standalone* release binary (`omp-linux-musl-x64`), checksum-pinned and run once during
  the build — the same shape as `opencode`, so the image still has no `node`, no `npm` and no `bun`.
  The npm package cannot be used at all: its native addon is glibc-only with no musl build.
  `docs/RUST-FIRST.md` records the exception in the narrowest terms.
- **The app's own copy of the sentence is gone.** Both apps render the host's `lines` verbatim
  (`credentials::auth_lines`), so the Mac, the phone and the web page cannot describe the same driver
  differently — which is how the false one shipped.
- **Three harnesses, and each has a real login the app can drive.** `duned/src/harness/drivers.rs`
  now holds OpenCode, `omp` **and Codex**, and one route — `GET /v1/providers` — answers all three with
  the same shape: `id`, `label`, `installed`, `version`, `transport` (`acp` or `acp-adapter`) and
  `login:{state, account, setup:{kind, url, code, instructions, providers?}}`, in table order. The
  engine's provider catalogue that used to live at that path is unchanged and still served, at
  `GET /v1/engine/providers`.
- **Codex runs through `codex-acp`, and the panel signs it in.** Codex has no ACP of its own, so the
  entry's ACP program is the `codex-acp` adapter (the CLI is still `codex`, which is what
  `codex --version` answers for install state); a host without the adapter refuses a turn in one
  sentence naming the install. `POST /v1/providers/codex/login` starts `codex login --device-auth`,
  reads its output as it appears, and answers **202 with the link and the one-time code**;
  `GET /v1/providers/codex/login/{id}` polls `harness/codex/auth.json` and flips to `ready` with the
  account that file names. A build that offers only the localhost-callback flow is answered with the
  link alone and an instruction that says no code is needed (never an invented one); a flow that
  prints neither is refused with one sentence that offers the API-key path, and a flow nobody approves
  stops being `pending` after fifteen minutes instead of waiting for ever. `cancel` kills the child.
- **One key per provider, written where each CLI reads it.** `PUT|DELETE
  /v1/providers/{id}/providers/{provider}`: opencode's key lands in `harness/opencode/auth.json`
  (0600), `omp`'s is handed to `omp auth import -` (its own encrypted `agent.db`), and Codex accepts an
  API key in the same `auth.json` it uses for ChatGPT. The answer carries `provider` and a `mask`,
  never a value. `GET /v1/providers/{id}/models` answers each driver's own catalogue — opencode's
  `models --standalone`, Codex's `debug models --bundled` (parsed as `provider/model`), `omp`'s config.
- **A bot can be bound to a harness that is installed but not signed in**, and its first turn is
  refused with one sentence naming the missing login (`409 harness_not_signed_in`) instead of a CLI's
  own stderr. Per-bot skills follow the driver the bot runs: `opencode` keeps `~/.claude/skills`, `omp`
  gets its agent directory's `skills/`, and Codex gets `~/.agents/skills` — the folder each actually
  reads.
- **The full image bakes Codex and its adapter, pinned as a pair** (`@openai/codex@0.172.0`,
  `@agentclientprotocol/codex-acp@2.12.1`, the version whose Codex dependency matches). Node enters
  that image only as their runtime; the slim image still has no Node at all.
- **A turn on a bot you are already talking to now starts at the prompt.** Measured on the live
  host, three real turns of one conversation were `child=cold` — every one — and paid `initialize_ms`
  1.1–5.2 s plus `session_new_ms` 2.4–9.9 s before the model was asked anything, on top of the
  model's own 1.5–5.5 s. The pool was not broken; it was **too short-lived**: `DUNE_HARNESS_WARM_IDLE`
  defaulted to 60 s and people answer in minutes, so the child was swept before the next message
  every time. It now defaults to 900 s, `DUNE_HARNESS_WARM_MAX` (default 4) caps how many children a
  host parks and evicts the one parked longest ago, and the host pre-warms the bot on screen by
  itself: dialling `GET /v1/bots/<bot>/events` or reading `GET /v1/bots/<bot>/messages` starts a
  pre-warm, because that is the seconds-before-typing window in which a child can be opened for
  free. A send that arrives while that pre-warm is in flight **waits for it** instead of opening a
  second child, and the pre-warm's retry window is now its own 10 s (`prewarm::RETRY_WINDOW`) rather
  than the idle window, so a bot whose child was swept can be warmed again seconds later. Per the
  daemon's own line: `to_prompt_ms` 13 268 → **0–1 ms** for the second message of a conversation.
  What is left is the provider: 28–41 s of silent reasoning on the slow turns, which the host cannot
  shorten and now does not pretend to.
- **The stream says what the turn is waiting for.** `message.start` was followed by nothing at all
  until the first delta — 4.8 s on a good turn, 41 s on a thinking one, which reads as a hung app.
  A turn now publishes `turn.stage` frames: `queued` (with `child: "warm"|"cold"`, so the app knows
  whether to expect a moment or ten seconds), `sent` (the prompt reached the agent — everything from
  here is the model) and `thinking` (the agent has begun producing something). The daemon's log
  gained `to_prompt_ms`, the host's share of the wait, which is the number that separates "ours" from
  "the provider's".
- **A document edited mid-conversation reaches the model on the next turn.** A warm (reused) session
  was given neither the transcript (correct — it already holds the conversation) nor the owner's
  named instruction documents (wrong — those are standing instructions, not history). So editing a
  document under a bot did nothing until its session was dropped, and a pre-warmed first turn never
  saw it at all. `TurnContext` now carries `instructions` apart from `context`: history goes only
  into a new session, standing instructions ride every turn.
- **The bot's computer is a computer now: a desktop, and a Chromium the bot drives.** The screen
  came up as a grey rectangle with a `Workspace 1` pill, because `fluxbox` is a window manager and
  not a desktop. `duned/src/desktop.rs` now starts a whole session per bot — `openbox` with a
  right-click root menu, `tint2` with launcher icons, a window list and a clock, `pcmanfm` drawing
  icons on a Dunebot sand-on-dusk wallpaper that is `include_bytes!`ed into the binary (so nothing is
  fetched, and a host with no network gets the same frame), `lxterminal`, and `xwallpaper`. Every file
  is written per bot into `<state>/display/desktop/<bot>/`. The `full` image installs `chromium` too,
  and `duned/src/bot_browser.rs` runs one instance on that screen — its own profile, a debugging port
  on **loopback only**, a fixed window size, a start page, the host's locale and timezone, and a
  `Page.addScriptToEvaluateOnNewDocument` shim for the simple headless tells. A bot drives it over
  CDP through `duned/src/cdp.rs`, a hand-written HTTP + WebSocket client (no Node, no puppeteer):
  `GET /v1/bots/{bot}/browser`, `…/browser/tabs`, and `POST …/browser/{navigate,screenshot,click,
  type,keys,eval,fill}`. **`fill` takes a vault reference, never a value** — `{selector|role, item,
  field}` is resolved by the host in `secrets.rs` and typed with `Input.insertText`, so a bot can sign
  in without the password ever reaching its context (and `eval` refuses to read a field's value back
  for five minutes after a fill). The desktop is controllable too: `GET …/desktop/windows`,
  `POST …/desktop/launch` (a fixed app table, never a command line) and `POST …/desktop/focus`. A new
  bundled skill, `bot-computer`, teaches a bot all of it — when to use this browser instead of a plain
  fetch, the screenshot-before-you-click loop, the fill rule, and what this does *not* beat
  (commercial anti-bot services, and a site's terms still apply).
- **Skills, MCP and Library: Done works again, and each row has a switch.** On 0.1.715 the Done
  button did nothing on exactly those three sheets. The cause was `duneSwipeToDismiss()`: its swipe
  affordance was a transparent 44 pt band laid over the top of the sheet with a
  `.contentShape(Rectangle())`, and a sheet's top 44 pt *is* its navigation bar — the band took the
  hit test for the whole strip, so the button underneath never received a tap (and a gesture that
  fails on a tap never hands the touch back). The band is gone: the same downward drag is a
  `simultaneousGesture` on the content, which competes with nothing and covers nothing.
- **A skill can be switched off without being deleted, and a new one can be added.** A host-served
  bot's skill is off when its `SKILL.md` is renamed to `SKILL.md.disabled` — the harness's own rule
  for what it loads — so the text and its description survive and it can be switched back on
  (`PATCH /v1/bots/<bot>/skills/<name>`); **Add skill** writes a new `SKILL.md` with frontmatter
  (`POST /v1/bots/<bot>/skills`, directory 0700, file 0600) and refuses a bad or duplicate name in a
  sentence. Both switches are drawn from the host's answer, so a row never shows a state the file
  does not have.
- **MCP servers have a switch, and it reaches the session.** The host keeps a bot's servers in
  `harness/mcp-servers.json` and passes only the enabled ones on ACP `session/new`, which is the one
  place a session is given its tools (`GET|PATCH /v1/bots/<bot>/mcp-servers[/<name>]`).
- **Routines says what it needs instead of printing a raw error.** Routines are the engine's
  `cron.manage`, and a Dunebot host has no scheduler: it answered `502 engine unreachable: IO error:
  Connection refused…` and the sheet showed that verbatim. The routes now answer `503 engine_only`
  with one sentence naming `cron.manage`, and the sheet draws that sentence as its content — no
  banner, no retry, no ＋. The feature-matrix row stayed `engineOnly` at the time; the host now runs
  routines itself, which the entry above records.
- **The bot's computer runs on the host, and a host with no engine has one.** Opening **Shared
  computer** on a harness-only host answered `the host refused the screen (502): engine unreachable:
  IO error: Connection refused (os error 111)` and the pane sat on *asking the host about the screen…*:
  every `/v1/display/*` route translated `display.*` to an engine that host does not have. `duned` now
  decides at boot where the screen comes from — an engine if one answers, otherwise **this host**, which
  starts `Xvfb` and `x11vnc` per bot itself (`display_host.rs`), one `-noreset` screen so reopening the
  pane resumes it, RFB bound to loopback and reached only through a single-use ticket. The thumbnail is
  one raw RFB frame encoded as a PNG by the daemon and `POST /v1/display/input` sends one
  `PointerEvent`/`KeyEvent`, both over that same socket — no screenshot binary, no X client library,
  and `display_container`'s ImageMagick dependency is gone with it. When the image genuinely has no
  display the refusal is one sentence naming what to install
  (*"this host has no display: Xvfb and x11vnc are not installed — install the screen packages …"*)
  instead of a 502 about a socket the owner does not own. `deploy/docker/Dockerfile.full` installs the
  screen packages, `DUNE_DISPLAY_BACKEND=host|engine|container` forces a backend, and the four display
  rows in `docs/FEATURE_MATRIX.md` are `host`.
- **Routines are the host's own now: the ＋, run-now, delete, and the schedule grammar.**
  `duned` owns a scheduler (`duned/src/routines_host.rs`): one private roster, `routines.json` under
  `$DUNE_HOME` (0600, written to a temporary file and renamed into place), read by the routes and the
  fire loop alike. `GET|POST /v1/routines`, `PATCH|DELETE /v1/routines/{id}` and
  `POST /v1/routines/{id}/run` sit beside the engine's per-bot proxy, which is now the fallback the
  app asks only after `engine_only` or 404. Both Routines sheets — the phone's and the Mac's — get the
  ＋ (with the New Routine form), **Run now** and **Delete…** on each row, the delete behind a confirm
  so a schedule that still fires cannot leave the screen on a refusal. A refused create is one
  sentence naming the forms the host reads: `every 15 minutes` (also `every 2h`, `every 15m`),
  `daily at 09:00`, five-field cron (`0 9 * * *`), or one ISO timestamp for a one-shot — and a
  one-shot already in the past is refused rather than born finished. A window missed while the host
  was off fires once on the first evaluation after boot and is recorded `late: true`; two missed
  windows are one catch-up run, not two. A routine's turn is headless — no owner channel is attached,
  so an approval request is answered at once with the narrowest allow the agent offered instead of
  waiting for an app that is not there, which is what a scheduled turn did before. The Mac panel no longer prints
  `the host refused the turn (503)`: an engine-only answer becomes the panel's own sentence, the same
  way the phone's sheet already drew it. The feature-matrix row moves from `engineOnly` to `host`, and
  routines on an engine profile are unchanged.

- **Settings → Bots: the default-instructions box is an editor, not a page.** The pane drew
  `TextEditor` with a minimum height inside a `List` row, so it grew to fill whatever the row was
  given and took the rest of the panel, pushing **Save** and its status line off the bottom. A fixed
  height on the editor alone did not hold (second screenshot, 2026-12-01): the row is proposed the
  rest of the panel, and the pane — a `VStack` with a `TextEditor` in it — accepted that proposal, so
  the box grew while the text view inside it stayed put. The editor is now a fixed eight-line box
  that scrolls inside itself **and** the pane pins its own vertical size, under **one** heading: the
  list's section header says *What a new bot starts from* and the pane no longer repeats it as its
  own title (the phone keeps the title, because its section has no header to borrow). The bot rows
  above keep their **Pinned** checkbox and **Settings** button.
- **The Mac's Skills sheet is two sections, like the phone's.** Bots → *Skills* listed the persona
  and its documents under a title that said *Skills*, dropped `memory` whenever the bot had not
  written it yet, and said nothing about the folders the harness was loading. It is titled
  **Instructions and Skills** now: **Instructions** first — persona, `soul` and `memory` with their
  character counts, an empty document saying it is not written yet, a row opening the shared editor
  — then **Skills** from `GET /v1/bots/{bot}/skills`, name and the one line its `SKILL.md` says
  about itself, with *"has no skills in its harness folder yet"* when the host lists none. The
  filter, refresh and **Done** stay, and a filter never drops one of the three documents a bot always
  reads.
- **Settings → Providers: one grid, one mask, the provider id once.** Every driver drew its own
  `HStack`, so the name, the `installed` pill, the mask and the buttons each started wherever that
  row's own text ended — a ragged right column. The pane is now four columns on one set of stops: a
  fixed status column (dot plus *installed*), a name-and-path column that takes the slack and
  truncates in the middle, one mask column, and a trailing button column aligned on every row. A
  login the CLI wrote used to read `opencode-go ••••qsYb opencode-go`, the id beside itself; the id
  is drawn only when it says something the driver's name does not, and the owner's label only when
  it says something neither does. A harness's warning sits under its own row in the text column, and
  the pane's explanation wraps in that column instead of printing across the buttons.
- **Settings → Connection: three actions, and no Disconnect or Sign in.** The pane had grown
  Disconnect, Connect, Connect a new server…, Sign in…, Manage Devices… and Sign out in one column,
  and two of them were the same door. It is now **Connect a server**, **Manage Devices** and
  **Sign out** — signing in is what *Connect a server* does for a saved host that is signed out,
  because that step lists the saved hosts beside the address field. Disconnect is gone (the wire
  redials on its own; the menu bar still carries the command), the host card and the footer stay, and
  the footer now describes only the three actions. The saved-host rows are rows rather than button
  piles: a press opens or signs in to that host, one quiet **Forget** removes it, and signing out a
  host that is not on screen is on its context menu.
- **No ellipsis on a settings button.** `Settings…`, `Connect a new server…`, `Sign out…`,
  `Manage Devices…`, `Check for Updates…` — on macOS a trailing ellipsis promises a sheet, and four
  of those five did not open one. Every button title in the settings window and About lost it
  (`Settings`, `Connect a server`, `Manage Devices`, `Sign out`, `Check for Updates`, `View log`,
  `Checking`), along with the panes' transient `Saving…` / `Removing…` / `Connecting…` and the Bots
  list's `Export…` / `Import…` / `Prompt for another platform…`. Labels only: every button still
  opens what it opened. Menu items keep theirs, because that ellipsis is the platform's and those
  really do open a panel.
- **The phone's Connection pane: the same three actions as the Mac's.** It still listed five —
  Disconnect, Sign in again…, Sign out, Sign out this phone and Connect a new server — with a footer
  about disconnecting the socket, because it was left behind when the Mac's pane was cut down. It is
  now **Connect a server**, **Manage Devices** (the device list, one push down) and **Sign out** (the
  pairing ends, as on the Mac); the host card, its state and its latency stay, and the footer
  describes only those three. The per-host sign-out that keeps a row is in **Saved hosts**, signing in
  is the connect page, and the banner's Retry is the reconnect.
- **The phone's Skills sheet: two honest sections.** One heading called a bot's instruction documents
  "skills", listed `Persona` and `soul`, and omitted `memory` entirely — the host names a document
  only once it has a file. The sheet is now **Instructions** (persona, `soul` and `memory` from
  `GET /v1/bots/{bot}/instructions`, one row each with its character count, `memory` listed even
  before it is written) and **Skills** (the folders in the bot's own `harness/.claude/skills`, from
  the new `GET /v1/bots/{bot}/skills`, name and the line its `SKILL.md` says about itself, with an
  empty state when there are none). Its title is *Instructions and Skills*, and tapping a document
  still opens the shared editor.

## [0.1.712] — 2026-11-30

- **A Mac can register with a host that has no engine, and the row says why when it cannot.** The
  socket ticket is minted at `POST /v1/token`, and that route read its body through a required
  `device_id`/`refresh_token` shape — so the empty object a session-bearer call sends was answered
  `422 missing field device_id` before the handler ever looked at the bearer. Computer use on a
  signed-in host therefore reported *the host refused the sign-in (422)* on a host that had already
  accepted the session, and the Computer row's Install button said *this host handed out no ticket*
  for the same reason: its requests built a device pair out of an account record whose refresh token
  is empty by design. Both now use the address's own credential source, the route accepts `{}` (or no
  body) with a bearer, and every failure is reported as the route plus the host's own sentence.
- **A credential card that runs out says when it expired, and the bot is told the value is gone.**
  Answering an expired card marks it `expired` (audited as `credentials.expired`) and answers `410`
  with the real instant; a bot polling the card or collecting its answer gets the same sentence
  instead of `nothing to collect yet`. The apps no longer print *could not send that; the card may
  have expired* for every failure — a `410` names the expiry, a `401` says the device is signed out,
  a `404`/`409` say what actually happened, and anything else repeats the host's `detail`.
- **The bot-instruction install reaches bots, not just the engine's shared root.** `POST
  /v1/local-computers/skill` wrote into the engine's `skills/` directory, which no harness child
  reads: an ACP bot's skills live in its own `~/.claude/skills`, i.e.
  `$DUNE_HOME/bots/<bot>/harness/.claude/skills`. The install and its read-only status now cover
  every harness-backed bot, answer `installed_for` plus a per-bot list, a bot created later gets its
  copy at creation, and the Computer row reads *Installed for N bots*.
- **A host sets itself up in the browser.** While the store holds no user, `duned` serves a
  first-boot wizard at `/setup` and redirects every `/app` page — the sign-in page included — there;
  the moment an account exists the wizard answers `404` and is never served again. One screen creates
  the owner (username, password twice, the same argon2id hashing as `duned user add`), asks how the
  host is reached — *this computer or my LAN*, plain HTTP where the password is the whole perimeter,
  or *Tailscale*, which the wizard can only report on: it reads `DUNED_TRUST_PROXY` / `TS_AUTHKEY`
  and a DNS name from the environment and says whether the sidecar is running, never that it joined
  one — and records the host's display name. The choice, what the process could see at the time, the
  name and when are one `documents` row; **Settings → Connection** shows them and records only what
  the host is running, so a mode cannot be switched silently. `duned user add` still sets up a
  headless host, and `duned status` prints one line saying setup is pending while there is no
  account. `docs/ACCOUNTS.md` §0 is the written version, including that there is no supported way to
  run first boot twice.

## [0.1.709] — 2026-11-30

- **A conversation has its own verbs on a host with no engine.** The apps used to get these from the
  engine; on a Dunebot host they are the daemon's own routes, all behind the device gate and all
  serving only a harness-bound bot: `POST …/conversation/reset` starts a fresh conversation and
  archives the previous transcript (rows kept, never deleted), `PATCH …/conversation` sets a title
  and a hidden flag beside the conversation, `POST …/conversation/archive` puts it away and
  `GET …/conversation/archived` lists what was kept with counts and first/last timestamps,
  `POST …/conversation/compress` asks the driver to summarise and folds the older rows into the
  conversation's base context while every original row stays in the transcript, and
  `GET|PUT …/instructions` (+ `…/instructions/{name}`) reads and writes the bot's persona (the
  binding's own field, so the next turn reads it) and its named documents. A mid-turn correction is
  `POST …/messages/{turn}/steer`: written as the owner's own row at the point it was sent and
  forwarded as a second `session/prompt` — or answered `501` with a sentence when the driver has not
  been seen to queue one. Schema 3 adds `conversations` and two columns on `harness_messages`;
  `docs/CONVERSATIONS.md` is the table of what each route does to history and to context.

## [0.1.704] — 2026-11-30

A bot can now answer through a harness you already own, and there is a browser app.

- **Turns run through OpenCode over ACP.** A bot bound to a harness sends and streams through the
  same `/v1` API the apps already speak: assistant text arrives incrementally, the turn can be
  cancelled, the per-bot lock refuses a second send with `409 turn_running`, and a harness that dies
  mid-sentence keeps the words it managed and respawns on the next send.
- **Pictures reach the model.** Images you attach are sent as ACP image blocks when the harness
  advertises image support; when it does not, the attachment is named in the prompt and reachable
  through the host file tool, so nothing silently disappears.
- **A host with no engine is a working host.** The connection is `GET /v1/health`, the bot list is
  the daemon's own `GET /v1/bots` merged with the engine's, opening a bot reads
  `GET /v1/bots/{bot}/messages`, an interrupt posts the cancel route with the turn id the stream
  announced, and an attachment uploads to the bot's own profile folders as the `@image:`/`@file:`
  reference the turn parser reads. Persona and model come from the binding. The relay stays for
  engine bots, unchanged.
- **A browser app, served by the daemon.** Chat, bots, history paging, attachments and the approval
  forms render at `/app` on the same origin as the API — no extra install, no CDN, no Node in the
  image.
- **Connecting to a server.** Both apps gained "servers on your network" discovery plus an
  add-by-address form that validates against `/v1/health` before saving; QR pairing is unchanged.
- **A lean multi-architecture container.** `duned` is a static musl binary: the slim image is 19 MB
  (9.8 MB on arm64) with no Python, no Node and no shell, and the full image adds OpenCode so one
  container is a working server. Both were built and run natively on amd64 and arm64.
- **Username and password sign-in (`duned` 0.10.0).** A person on a phone or in a browser bookmark can
  now sign in with a username and a password instead of a pairing code, and both ways in mint the same
  session row — so a paired device appears in the same device list and is revoked by the same route.
  Passwords are argon2id (64 MiB, t=3, p=1); a session token is 256 random bits and only its SHA-256
  is stored; expiry is 30 days absolute and 7 days idle, checked in `require_device` beside the
  pairing ticket. `duned user add|reset|list` reads the password from stdin or a prompt, never an
  argument, and `reset` revokes every session of that user. `docs/ACCOUNTS.md` states the threat model
  and the gaps (no MFA, no mailer, TLS is the operator's).

## [0.1.703] — 2026-11-29

The product is Dunebot. This entry records the whole of that — the name a person meets, the artwork
it arrives in, and the documents that describe it — and nothing about how the code is laid out.

### Added
- **A brand guide, in two halves.** `docs/brand/brand.md` holds the design decisions: the palette
  (night, sand, ember, cream, mute), the type ramp, one motion curve, and the voice rules.
  `docs/BRAND.md` holds the rules an implementation is held to: clear space, the minimum size and its
  flat cut, the icon grid, where every asset lives, the four eye states, and the do-nots — no mouth,
  no antenna, no seventh colour, never invert the eyes.
- **The mark, in every size the platforms ask for.** Nineteen PNG icon sizes with their `Contents.json`,
  1024 masters square and rounded, the horizontal lockup, and a 1290×2796 launch splash.

### Changed
- **Both apps are Dunebot.** The display name, the menu-bar name, the About panel and its credits, the
  window title, the reply banner, the Live Activity and the launch screen say Dunebot, and the app icon
  is the mark on both platforms.
- **The documentation is Dunebot's own.** The README, the prerequisites, install, apps, pets,
  architecture, security, credentials, integrations, import, troubleshooting, QA and agent-runbook
  pages are written for Dunebot and its host service, `duned`; the host-service reference page is
  `docs/DUNED.md`. The flat index in `llms.txt` matches.
- **The host service is `duned`.** Its paths (`/opt/dune/bin/duned`, `/var/lib/duned`,
  `/etc/dune/duned.env`), its unit and launchd label, and its environment variables follow the
  product name.

## [0.1.702] — 2026-11-29

### Fixed
- **The bot's state row lines up.** The little face beside "thinking it through…" was baseline-aligned in a row
  whose text has no baseline, so its bottom pinned to the words' baseline and its centre sat level with the top
  of the line — a superscript, on both the phone and the Mac. The pair is now a centred line: the face is sized
  from the text's own line height (1.2×, so it follows ⌘+/⌘−), the gap is one named 6 pt, and a phrase that
  would wrap is held to one line so the centre stays the first line's centre.

## [0.1.701] — 2026-11-29

### Fixed
- **A picture a bot sends now looks like a picture.** Three shapes used to fall through to a file chip: a saved
  image the reply links to in the workspace, an `@image:` line on an assistant row (the parse was gated on the
  row being the owner's), and a picture on a tool row, which had no renderer at all. All of them now draw the
  same rounded thumbnail the owner's own attachment draws, and tapping it opens the same image viewer on both
  platforms. A PDF or a doc from a bot stays a chip, as it should.

## [0.1.700] — 2026-11-28

### Fixed
- **The socket stays warm.** Idle connections were being cut at ~14 m 32 s–15 m 15 s by the proxy in front of
  the host — no close frame, no ping, and `hermeyd` has no idle timer — so the app reconnected roughly every
  quarter of an hour and one replay aborted with "connection reset". A 240-second keepalive now goes out only
  when the wire is idle, and an event replay survives one aborted send.
- **Offline no longer spams the log.** The cache sweep is skipped entirely while the transport is down, and
  `transcript refresh failed: not connected` is logged once per disconnect instead of on every sweep.
- **`highest=` in the update log is bounded.** A stale record (1011 from an old numbering) is rewritten to a
  plausible value once and announced, so the diagnostic reads honestly.

## [0.1.699] — 2026-11-27

### Fixed
- **The task strip stops when the work stops.** A finished board now leaves no strip above the composer
  instead of folding to a summary line.
- **A small board no longer fills the screen.** The expanded list was given an unbounded height ceiling, so a
  two-row checklist claimed most of the phone; it now hugs its rows (and still scrolls past eight).

## [0.1.698] — 2026-11-27

Everything from the seven-area feature audit that was a real defect. Each fix landed with a test that fails
without it.

### Fixed
- **Voice**: a barge-in no longer re-trips on every 30 ms block (it latched, so sustained speech over a reply
  fired ~33 interrupts a second and truncated the captured question to its last ~1.2 s); a reply is only spoken
  for the turn the loop actually sent; and stopping during the permission prompt can no longer tear down the
  next conversation's microphone.
- **Chat**: the transcript generation guard was dead code, so a resume that only re-decorated rows was treated as
  unchanged and the caches served the old rows — the reason a picture sent from one device could fail to appear
  on the other. Deletes in the already-paged half now disappear from the screen too.
- **Composer**: Send claims the turn before its first await, so a second ⌘↩ during the truncate round trip can no
  longer send the same message twice; the Mac can send an attachment-only message; bare `/status`, `/memory`,
  `/model` and `/reasoning` are sent instead of re-matching the popup forever.
- **Updates**: the iOS feed is read from the Pages document first (the release asset is only a fallback), so a
  `hermeyd` release being "latest" no longer makes the check answer "not installable here"; host update "Try
  again" works instead of POSTing and then reporting failure; a manual Check now surfaces its own card even when
  it joins an in-flight launch check.
- **Host**: a proxied pairing request can no longer mint a code (it could, through `tailscale serve`, for any
  tailnet peer), the engine token is scrubbed from the dial log, a socket that races a revoke closes 4403, and
  the update state is written before the binary is swapped so a failed write installs nothing.
- **Attachments**: the byte cache is keyed by profile + reference, so two profiles with the same file name no
  longer serve each other's bytes.
- **Faces**: the desktop pet's drawn avatar animates again (it was frozen at the rest pose inside its host view),
  a glass body shrinks under a mark instead of drawing full size behind it, and the glass silhouette follows the
  pose instead of freezing at whatever pose first drew.

### Changed
- **`hermeyd` 0.8.28** — pairing, logging, revoke and update-state fixes; deploy with the app.
- Documented, not fixed: Mac Sparkle installs cannot pass the signature check while the build is ad-hoc signed
  (`docs/SECURITY_TASKS.md`).

## [0.1.697] — 2026-11-27

### Added
- **The task board is on screen.** Every long task a bot runs already records a `todo_list` — the app never drew
  it. A strip now sits directly above the composer on both the phone and the Mac: `Tasks 3/12` with one row per
  item, ticking live as the bot updates them, opening itself while something is in progress and folding to
  `Tasks 12/12 · done` when it is finished. Tap to open or close it. Nothing is drawn when a bot has no board.

## [0.1.696] — 2026-11-27

### Security
- **A tag name can no longer run code in CI.** Every workflow that put a `github.*`, `inputs.*`, `steps.*`,
  `env.*` or `secrets.*` value inside a `run:` script now passes it through `env:` and quotes it; a workflow test
  fails the build if one comes back. The release job had `contents: write`.
- **Plaintext sockets are refused off the loopback.** Pairing used to test `URLComponents.host` against
  `"[::1]"`, which never matches, and a decoded pairing address could carry `ws://` into the API, socket and
  local-computer URLs. One loopback predicate now decides, a remote address is upgraded to `wss://`, and the
  fallback that would have re-emitted the plaintext URL is gone.
- **The insecure-TLS escape hatch is explicit and loud.** `--insecure` prints a warning when parsed, nothing
  retries it on error, and `fetch` refuses anything that is not http(s).
- **Reasoned allowlists** so the next audit is signal rather than noise: gitleaks for Sparkle's *public* key and a
  UserDefaults key name, osv for the unmaintained-only `unsafe-libyaml`, semgrep for git blob SHA-1 and test
  `eval`, bandit by path for the test harness. Re-sweep: zero unsuppressed high/critical.
- **Dependencies**: `url` 2.5.9 (stack overflow on nested `blob:` URLs), `rusqlite` 0.43 with
  `libsqlite3-sys` 0.40 and a current SQLite (CVE in the bundled copy), `serde_yaml` → `serde_yaml_ng`.

### Changed
- **`hermeyd` 0.8.27** — carries the SQLite and URL fixes; deploy this one with the app.

## [0.1.695] — 2026-11-27

### Added
- **Attachments travel between your devices.** A photo sent from the phone was stored on the host and left
  behind as a bare path, so the Mac showed a sentence with a filename in it. Now an `@image:` reference draws as
  a thumbnail you can tap to open full size, and a `@file:` reference draws as a chip with its name, type and
  size — on the phone and on the Mac, in the same conversation, both directions.
- The host serves those files itself (`GET /v1/attachments`), scoped to the profile's own `images/` and
  `attachments/` folders, refusing traversal, other profiles, symlinks and anything over 32 MiB; bytes are
  cached per device so a relaunch still draws what it has seen.

### Changed
- **`hermeyd` 0.8.26** — carries the attachment route.

## [0.1.694] — 2026-11-27

### Fixed
- **The update prompt appears without pressing anything.** A cold start already asked, but on iOS "starting the app"
  is nearly always a resume, and the resume path was throttled to one check a day — so a release published after
  the last check stayed invisible until tomorrow. Launch and every return to the front now ask (a repeat within
  15 minutes of the same session is still skipped).
- **Check now can no longer say "up to date" when the feed has something newer.** A stored "highest offered build"
  was allowed to refuse a fresh document; it now cannot veto anything. The row also stopped using one sentence for
  six different outcomes — up to date, offered, newest entry not installable here, feed unreachable, declined, or
  already in flight are each named, and every check logs `advertised=… installable=… installed=… offer=…`.

## [0.1.693] — 2026-11-27

### Fixed
- **The voice loop now finishes what you say.** The end-of-speech level was measured against an estimate of
  the room taken from your own first words, so it could sit *above* your normal speaking voice and no sentence
  ever ended. The room is now tracked continuously from quiet audio only, and the boundary is set below the
  voice actually heard — 0.45 × the voiced average, floored at 60 — so a pause always ends the sentence.
- **Stopping by hand keeps the sentence.** Tapping stop mid-sentence now transcribes and sends what was heard
  instead of throwing it away, and a 20-second ceiling ends a runaway utterance.
- **"Stop" is heard wherever the audio is transcribed.** The spoken stop phrase is tested first in the one
  shared transcription path (pause, ceiling, manual stop) and sends nothing — before this it could only be
  recognised after an utterance had ended, which on the phone never happened.
- **The update feed is read from the release asset**, whose CDN keeps no 10-minute copy, so a fresh release is
  visible immediately rather than after the GitHub Pages edge window.

## [0.1.692] — 2026-11-27

### Changed
- **One audio control in the composer.** A tap starts the hands-free conversation, a hold dictates one
  message into the draft; the first time you see it, one dismissible line says so. The second glyph is gone.
- **Voice is on the keyboard.** Settings ▸ Shortcuts gains **⌥⌘V** (start/stop the conversation) and
  **⌥⌘D** (dictate into the draft), both rebindable like every other row.

### Fixed
- **The iPhone's voice loop can now finish a sentence.** The last build fixed its ears by moving to the same
  audio-session mode as the working dictation mic; this fixes the other half — the end-of-speech level sat
  below the room's own noise, so an utterance never ended and no turn was ever sent. The level is now derived
  between the measured floor and speech, and the log names what it used.
- **The update prompt goes straight to the newest build.** The feed is fetched cache-busted (GitHub Pages
  answers with a 10-minute edge copy and ignores `no-cache`), and an offer is always the newest installable
  build — never the next one above what you have, so a device several versions behind upgrades in one hop.
- **`hermeyd` 0.8.25** — the release tag now only points at a commit whose manifest matches it (0.8.24 was
  published from a commit that still said 0.8.23, which is why the host installed it and rolled itself back).

## [Unreleased]

## [0.1.691] — 2026-11-27

### Fixed
- **The iPhone's voice loop should hear you now.** Its audio session ran in `.voiceChat` mode, the system
  voice-processing input, while the dictation recorder beside it — which works on the same phone — uses
  `.spokenAudio`. The loop now uses the working mode, tunes its listening floor for a quiet stream instead of a
  fixed constant, and logs the RMS and peak of its first five blocks so a silent stream is visible rather than
  guessed at. The Mac's numbers are unchanged.
- **The parked-glass note no longer carries a tailnet address** (it failed the repo's secret scan).

## [0.1.690] — 2026-11-27

### Fixed
- **The iPhone's voice loop says what it is doing, and its control looks like what it is.** It drew a plain
  microphone while listening, one glyph away from the dictation mic beside it — and when the loop failed to start
  the strip read "Voice stopped" with no reason, so a failure looked like nothing happening. The loop now stays in
  the waveform family in every state, a failure prints its sentence, and every step of the start path is logged
  under `voice`: permission, audio session, input format, tap, engine, first buffer, voice detection, endpoint,
  transcription and each phase change.
- **The bundled agent-cards skill matches the shared copy again** (it had drifted, which failed a guard).

## [0.1.689] — 2026-11-27

### Added
- **Voice conversations, hands-free.** One tap on the waveform in the composer opens the microphone and keeps it
  open: you speak, your words appear as a message, the answer is spoken back, and it listens again. Talking over
  a reply stops it and becomes the next turn, a spoken "stop" ends the loop, and the microphone is released on
  every exit — toggle off, leaving the bot, backgrounding, a call taking the session, or a failed request.
  The device does the endpointing (600 ms of silence ends an utterance, a cough is not a turn); the host
  transcribes with Groq and speaks with ElevenLabs, sentence by sentence, so the first words arrive while the
  rest is still being generated. Built on the same machinery as Hermes' own voice mode: a rolling-floor barge
  detector with quiet-room calibration, a Whisper-on-silence filter, a strict stop phrase, a self-echo guard and
  markdown-to-prose projection.

### Fixed
- **Updating a bot's avatar reaches its pet.** A save of a drawn avatar left the desktop pet showing the face it
  was created with, because only classic-face changes refreshed it; the pet now follows the saved avatar. (It
  follows the save, not the unsaved draft — in-window surfaces follow the draft, surfaces outside the window
  follow the save.)
- **The glass halo no longer bands**, and hermeyd is 0.8.23 with a published tag for this release.


## [0.1.688] — 2026-11-27

### Fixed
- **The halo's fade no longer bands.** The glow was added after the shader's dither, so it stepped into the 8-bit
  target; it now goes through the same half-bit dither and the far field varies by a single level.

### Changed
- **Hermeyd 0.8.22**, and every release now publishes a matching `hermeyd-v<version>` tag, so the host's update
  check can never again report "could not check" because the feed had no hermeyd release to compare against.

## [0.1.687] — 2026-11-26

### Changed
- **Brighter faces, with a little glow.** The glass body is lit further on dark surfaces and carries a short
  tinted halo plus a faint inner luminescence, so a face pops on the pane instead of sitting dark behind its rim.
  The eyes keep their contrast floor; a light page looks as it did.

### Fixed
- **A preset changes the shape, not just the caption.** The editor's preview and the header now draw the draft's
  own body, and the drawing cache is keyed by that body, so choosing Mug actually gives you a mug.

## [0.1.686] — 2026-11-26

### Fixed
- **No more black faces.** 0.1.685 let the glass transmit whatever it sat on, so over the app's near-black
  pane the body became the background — black — and the eyes sat at 1.1:1 against it. The material now carries
  its own hue on top of what shows through, scaled by the backdrop's luminance: over the pane a face is a dark
  *coloured* glass (measured on the 200 pt render: a saturated terracotta body with black eyes at better than
  3:1), over a light page it stays bright and transmitting as before.

- **Bot faces are coloured glass on a dark page again, not black shapes.** 0.1.685 made the body
  transmit the surface it is drawn on — brighter and truer over a light page, and black over the bot
  list, because transmission *multiplies* its backdrop: on the app's own pane (`#1E1E1E`) every bot was
  its hue multiplied by nothing, and the eyes fell to 1.1:1 against the pane, so the faces read as
  outlines and nothing else. The body now also *adds* its own colour, at a level that is a function of
  the page's own luminance: nothing on a light page (0.1.685's transmission is untouched, and measured
  identical), the material's full `jewel` hue on a dark one. Measured on the shipped amber body: the
  centre sits at 0.173 relative luminance against the pane's 0.013 (hue 16°, chroma 0.67) and the eyes
  read 3.9:1, up from 1.1:1; on the light page 0.594 and 11.2:1, unchanged. The desktop pet, which
  cannot name a page, is bit-for-bit what it was.

## [0.1.685] — 2026-11-26

### Changed
- **The glass transmits, and it is brighter.** The body no longer sits on an invented studio: its plate, its
  twelve interior slices, its back wall and its internal focus all take the colour of the surface the avatar is
  drawn on (the theme's own pane and page tokens). Absorption came down so light gets *through* it — at 200 pt
  the path passes 94/55/31 % instead of 90/32/19 % — and the softbox is scaled by the room's own light instead
  of being nine times brighter than it. Over the pane the centre sits within 10 % of the background instead of
  163 % above it; over a light page it is bright rather than dim, and the eyes keep their contrast.

### Added
- **Settings ▸ Shortcuts.** Every keyboard action in one list — Navigation, Conversation, Message, Window —
  with a recorder, a per-row reset and Restore Defaults. The Mac menus read the same list, so a rebound key
  takes effect without a relaunch. A combination another action already owns is refused and named; macOS's
  own combos (⌘Q, ⌘W, ⌘,) cannot be taken; ⌫ clears a row.
- **Message Actions… (⌘⇧M)** opens the row menu from the keyboard for the message Tab is on.

- **Rebindable keyboard shortcuts, in Settings → Shortcuts.** Every key the Mac app answers to is now
  one row in one registry — its id, what it does, which menu it lives in, and the combination it holds —
  and the menu bar, the ⌘K palette's hints and the new **Shortcuts** tab all read that table instead of
  spelling combinations of their own. Each row has a recorder (press the field, then the combination;
  Escape cancels, ⌫ clears it), a per-row `↺` and one **Restore Defaults**; bindings are stored per app
  in `UserDefaults` (`hermey.shortcuts`, overrides only, unknown ids ignored) so a build that adds an
  action needs no migration. Two actions cannot share a combination — the row that tries names the one
  that already has it and nothing is written — and macOS's own ⌘Q, ⌘W and ⌘, are refused outright. A
  rebind applies immediately: SwiftUI's `.keyboardShortcut` cannot be rebound at runtime, so an AppKit
  pass writes `NSMenuItem.keyEquivalent`/`keyEquivalentModifierMask` for the real items on every change
  and again on activation. Three verbs are new to the keyboard and were only ever buttons or hints
  before: **Copy / Edit / Delete Last Message** (⇧⌘C, ⌥⌘E, ⌘⌫), **Next / Previous Bot** (⌥⌘↓, ⌥⌘↑), and
  **Refresh Conversation** (⌘R), which the palette had advertised for months with nothing bound to it.
  The pane is Mac-only: the phone has no hardware keyboard to bind, so it has no such screen.

### Changed
- **The ⋯ under every message is gone.** The right-click menu on the Mac and long-press on the phone carry
  every verb; rows are tab stops with a quiet hairline instead of a focus ring.

### Fixed
- **The bot settings header draws the face.** It drew a stale snapshot (blank for a bot with no classic face);
  it now shows the bot's own avatar, and while the Avatar tab is open it follows the draft as you pick.
- **The small face on the working line is 15 % larger**, hung off the text baseline so the row does not shift.

- **The settings header now wears the face you are choosing — and shows it at all.** The bot's avatar
  beside its name in the Mac bot-settings sheet and on the iPhone settings screen was resolving the
  *stored* face only, so with the Avatar tab open you picked Hourglass, the 200 pt preview became an
  hourglass, and the head beside the title stayed on the Cat you had saved last week — which reads
  exactly like "the presets do nothing". It also depended on the avatar lib…10482 tokens truncated…e}/{name}` now serves those documents beside the pictures
  for a cross-device open. Two more ways in — `POST /v1/office/extract` for an
  app or a script (`{"block", "text", "notes", …}`), and an `attachments` array on
  `POST /v1/bots/{profile}/message` for a bot handing a document to another bot — and one way back: a
  bot writes the file in its workspace and links
  `/v1/workspace/<profile>/file?source=workspace&path=…`, which the apps turn into a file chip (the
  route canonicalises both sides, so `..`, absolute paths and symlinks out of the folder are
  refused). No new crate is a C dependency (`lopdf`, `zip` + `quick-xml`), and the image paths are
  untouched.

### Fixed
- **The bubble shows only what you typed** when a file was attached — the text the host extracts for the
  bot is no longer drawn into your message after a reload.
- **Quick Look** compiles: the preview view's initializer is failable and is now bound rather than assumed.

## [0.1.646] — 2026-11-24

### Fixed
- **A reply now appears in the conversation it belongs to, without switching away.** The desktop was showing
  the previous message and the "musing…" indicator while the sidebar already had the new one: a reply that
  arrives while the pane is open could be filed against the wrong session and dropped, and the indicator only
  ever cleared on one specific event. Both are fixed — the pane settles the turn from the host's own answer,
  and it follows the bot's conversation if the host moved it.
- **Group chats show their heading on the desktop**, under Group chats, the same way the bot categories do —
  and fold with them.

### Changed
- **Pet callouts are black with white text.** A frosted material samples whatever is behind it, so over a
  bright wallpaper it was a white panel whatever tint sat on top; the fill is a near-black now, with white
  text, a faint white hairline and the same curved tail and placement.

## [0.1.645] — 2026-11-24

### Changed
- **The bot panel's buttons sit evenly in their corners.** The bell, ＋, Settings, search and the sidebar
  toggle were 12 pt in from the sides but only 4 pt from the top and bottom, so a corner button looked twice
  as far across as it was up. Both chrome rows use one 10 pt margin on every side now, and the rows grew by
  the difference.
- **Settings ▸ About states the host version on one line with its action.** Version and state together, and
  `Check now` is a real button on that same line instead of muted text stranded at the far right; the state
  is toned — normal when current, accent when an update is available, warning when the host cannot be asked.

### Fixed
- **An error from another conversation no longer appears in yours.** Host errors were drawn in whichever
  chat was open, because the event did not say which session it belonged to — which is how "No LLM provider
  configured" appeared over a healthy conversation. An error is now shown only in the conversation it
  belongs to; anything else goes to the log.

## [0.1.644] — 2026-11-24

### Added
- **One word on the island.** The Dynamic Island now says **Working** while a bot is busy, **Needs you**
  when it is blocked on an approval or a question, and **Finished** when the task is done — readable
  without expanding it. The elapsed time moved to the expanded view.
- **The host updates itself, from either app.** When a newer hermeyd is published, the bell lists it with
  its version and an **Update** button (Settings ▸ About on the Mac too). One press downloads it, checks the
  published checksum, swaps the binary and restarts the service, with the host's own stages in the row.
- **Rollback is automatic.** The previous binary stays on disk; if the new one does not stay up, two failed
  starts put it back and the row says so with both versions.

### Fixed
- The Live Activity's coordinator now publishes the phase alongside the step, so the pill cannot show a word
  the card disagrees with.

## [0.1.639] — 2026-11-23

### Fixed
- **The View menu no longer offers tabs.** "Show Tab Bar" and "Show All Tabs" were the system's window-tab
  items; Hermey has no tabs, so both were always dead. They are gone — the text-size commands and Enter Full
  Screen are untouched.
- **Settings ▸ Agents ▸ Bot instructions tells the truth, and Install works.** The row asked the host for the
  skill and got an answer that meant "not found", so it sat on *Unavailable* on a healthy host while the
  button's own result went nowhere. The host now reports what it actually has — installed, out of date, or
  missing per agent — and the button does the work and says what happened; if it cannot act, the row says
  why instead of going quiet.
- **The Live Activity on the Lock Screen has words in it.** It drew a card with no text at all and never
  refreshed during a turn. It now names the bot and what it is doing — thinking, reading, running a tool,
  streaming the reply — updates as the turn moves, and ends with *Done* plus the first line of the answer.

- **The View menu no longer offers tabs.** "Show Tab Bar" and "Show All Tabs" were AppKit's automatic
  window-tabbing items: Hermey has one window per scene and never a tab, so both sat above the
  Bigger/Smaller/Default Text Size entries as items that could not do anything. `NSWindow
  .allowsAutomaticWindowTabbing = false` is now set in the app's own `init` — the only place it is
  honoured, because it has to be decided before the first window exists — and `WindowTabMenu.purge()`
  drops any item of that family that grew in anyway (by AppKit's selector, with the two titles as a
  backstop). The text-size commands and Enter Full Screen are untouched.

- **Settings ▸ Agents ▸ Bot instructions says what the host actually has, and the Install button
  reports what it did.** The row read `GET /v1/local-computers/skill`, and hermeyd answered that path
  with a **404 placeholder** — so `refreshSkill` saw a non-2xx, set `skill = nil`, and the row sat on
  *Unavailable* for ever while the button's own `POST` result was thrown away by `try?`. The GET is a
  real read now (`skills::inspect`): it decides each target directory exactly as `write_skill` would —
  `current`, `stale`, `foreign` (the owner's own skill, left alone), `missing`, `platform-skipped`,
  `unreadable` with its reason — and writes nothing, so the row may ask as often as it likes. The row
  therefore shows Installed / Not installed / Update available / Yours, `Unavailable` only for a host
  that did not answer, and a sentence under the button in every other state: why it is disabled
  ("Pair a host first…", "Installing…"), the host's own `detail` with its status code when a press
  failed, or the directories an install could not write. The `POST` route reuses boot's install and
  emits one `local_computer.skill` audit record. `hermeyd` 0.3.9.

## [0.1.637] — 2026-11-23

### Changed
- **Bigger bar icons.** Every icon in the bot list's top and bottom bars is 25% larger, glyph and click area
  together — the bell, ＋, Settings, update, search and sidebar toggle on the Mac, and the bell, gear and ＋
  on the phone.
- **The waiting list looks like the list it belongs to.** On the phone the sheet now opens at the height its
  rows need instead of a mostly empty panel, its header sits just under the grabber, and each row carries
  the unread badge on the avatar's corner — with the bot's name, time and last line aligned the same way as
  the bot list.

### Fixed
- **No more blue ring around a waiting row on the Mac.** That outline was the system's keyboard-focus ring;
  rows show a hover highlight now and are still usable from the keyboard.

## [0.1.636] — 2026-11-23

### Changed
- **Updates no longer interrupt you at launch.** The app still checks once when it opens, but it no longer
  puts a dialog in front of you when it finds something. Instead a small ↓ button appears on the bot list's
  bottom bar, just left of search: press it and the normal download-and-install window opens. Skip an update
  and the button stays away until the next launch.
- Settings ▸ About ▸ Check for Updates… works exactly as before, and nothing installs without a press.

## [0.1.635] — 2026-11-23

### Added
- **Reactions follow you.** A reaction is kept by the host now, not by the device that made it: react on
  the Mac and the phone shows it, react on the phone and the Mac shows it — live, while the conversation is
  open. Reactions you already had on a device are sent to the host once, so nothing is lost. Unpaired, both
  apps keep working exactly as before, locally.
- **A bell that says what is waiting.** The bot list's top row is now the bell and the ＋ menu. The bell
  lists the bots with unread replies, most first, each with the first line of its last message; pick one and
  it opens with that bot. iOS gets the same bell, right beside Settings.

### Changed
- **The bot list has a floor bar.** Settings moved to the bottom left; search and the sidebar toggle to the
  bottom right. The list fades into both ends of the panel over the same 26 pt, so no edge cuts a row.
- **An empty composer says who you are writing to** — "Message Cody", the same words the phone shows.

### Fixed
- Two compile-time faults the app build caught before release: the reaction table was cleared with an array
  literal where Swift needs a dictionary one, and the reaction key took the row id at the wrong width.

## [0.1.633] — 2026-11-23

### Added
- **The pet tells you when a bot answers while you are away.** If Hermey's window is minimised (or the app
  hidden) and a bot you asked something replies, that bot's pet hops once and wears a small badge with the
  count. Click the pet and the balloon opens with the reply; the badge clears with it — and the dot in the
  app's bot list clears at the same time, because both read the same count.
- It stays quiet when you are already looking at the window, and it does not hop for a reply its own
  balloon is showing.

## [0.1.632] — 2026-11-23

### Fixed
- **No more eyes drawn over the faces that already have them.** The pet's own icon carries its eyes — the
  cloud's two vertical bars — and an overlay of horizontal eyelid shapes crossed them into a doubled,
  T-shaped face. Nothing is painted on the art now.
- **The blink is the body.** A deeper squash (0.74) of the whole icon, which is what a cartoon face does
  when it blinks.
- **Looking around is the icon drifting.** A few points left and right every two to five seconds, carried by
  the picture itself. Reduce Motion still stops the drift.

## [0.1.631] — 2026-11-23

### Changed
- **The pet's balloon keeps the conversation.** Closing it no longer throws the last question and answer
  away: reopen and it is still there, selectable and copyable. A **New** button sits beside **Copy** — only
  when there is something to clear — and starts a fresh ask.
- **It no longer covers the pet.** The bubble seats above-right of the icon, falls back to above-left and
  then above, and never overlaps the pet; the tail root lands on the pet's edge rather than the bubble's
  middle.
- **Eyes.** The face gets pupils that drift left and right every few seconds and a blink whose eyelid band
  closes over the shipped eye bars — on its own cycle and when you click the pet. Reduce Motion stops the
  drift and gentles the rest.
- **Dragging tracks the cursor.** The window follows each mouse-drag event directly instead of animating,
  so it no longer lags behind the pointer.
- **Much more see-through.** The callout is now 70% transparent — a thin material with white at 0.16 over
  it — with a faint text shadow so the ink still reads on a busy wallpaper.

## [0.1.630] — 2026-11-23

### Changed
- **The balloon is glass now.** It was an opaque near-white sheet; it is a frosted callout — a material with
  white at 0.38 and a thin inner rim — so a dark wallpaper tints it grey-blue and a bright one cream, while
  the ink stays readable.
- **A real callout shape.** Corners are 26 pt and the tail is a curved 26×13 shape with a rounded tip instead
  of a straight triangle, still pointing at the pet wherever the bubble ends up.

### Fixed
- **The answer is visible again.** It was being drawn into zero height — the reply arrived, Copy could hand
  it over, but nothing appeared in the bubble: a `ScrollView` measures as nothing inside a panel sized to fit
  its content. It is a self-sizing text now.

### Added
- **Long answers grow, then scroll.** The bubble expands with the reply up to 240 pt and scrolls past that,
  so a two-line answer makes a small bubble and a long one stays readable instead of stretching off the screen.

## [0.1.628] — 2026-11-23

### Fixed
- **The pet's balloon gets its answer.** Four faults stacked in the host's ask path: it waited for the
  wrong side of the conversation (your message rather than the bot's reply), polled the engine's runtime
  session id instead of the stored one, opened the retired engine home where no profile database lives,
  and anchored its search on a timestamp taken *after* the question was delivered. All four are fixed, so
  a question typed into a balloon now comes back as the answer instead of sitting on "thinking" while the
  reply appears only in the app.
- The pet also stops slurring its own fix: the guard tests now allow the ask-path change that ships with it.

### Changed
- **The balloon is a callout, not a box.** Near-white at 0.82 over a material in both app themes, with a
  tail that follows the pet even when the bubble has to be nudged back onto the screen.
- **Pets float.** The icon casts its own soft shadow inside the transparent window.
- **Pets blink.** A quick squash of the body on a random 3–9 second timer, and clicking a pet adds a hop
  and a double blink as the balloon opens. Reduce Motion keeps the hop off and gentles the rest.

## [0.1.627] — 2026-11-23

### Fixed
- **The pet can ask.** Every question came back as "not found": the host's `ask` route only accepted calls
  from its own machine, and both apps reach it through the tailnet proxy. It now accepts a call that carries
  your device's ticket — and still answers an unauthenticated proxy exactly as it answers an unknown route.
- **The balloon blends.** It was an opaque sheet sitting on whatever desktop it happened to open over; it is
  now a translucent material with the theme colour over it, so the wallpaper and windows show through and the
  text stays readable.

## [0.1.626] — 2026-11-23

### Added
- **Desktop pets.** Each bot can put itself on your desktop: in that bot's settings, turn on *Show on the
  desktop* and its own picture appears — no frame, no window background, just the icon on your wallpaper.
  It bobs, tilts and occasionally hops; drag it anywhere and it remembers where you left it, per screen.
- **Ask it something.** Click the pet and a balloon opens with a field. Type, press Return, and the balloon
  shows it is thinking, then the answer — scrollable, with Copy. Escape or a click away dismisses it.
- **Right-click → Close pet** takes it off the desktop and switches the setting off, so it is the same one
  switch that brings it back.
- Clicks on the transparent part of a pet reach whatever is underneath: the pet occupies its icon, not a
  rectangle of your screen.
- Reduce Motion is respected — no hops, and a much gentler bob.

## [0.1.625] — 2026-11-23

### Added
- **⌘K opens this bot's soul.** The command palette has "Edit this bot's soul": one verb, one sheet, for
  the bot on screen — no detour through settings to find the tab. Saving writes to the host, and the editor
  still says the thing that matters: a conversation already open keeps the soul it started with until it is
  reset.

## [0.1.624] — 2026-11-23

### Fixed
- **The Mac's conversation pane stops fighting the reader.** Two faults in the code that holds your
  place while older messages load:
  - the position was armed whenever the transcript merely *grew and its first row changed* — which is
    what a resume looks like — so the pane scrolled although nothing had been inserted above you. The
    guess is gone; only a real "load earlier" arms it now.
  - one page could move the pane several times, because the lazy list re-measures itself as it lays
    out and every re-measure applied the correction again. A prepend now corrects once.
- **If it still moves, the log says why.** New `paging · anchor …` lines record when the hold was armed
  (and from which signal), corrected by how much, released, or — the important one — that a size change
  happened with no hold at all.

iPhone was never affected: it has no such hold, which is exactly why it felt smooth.

## [0.1.623] — 2026-11-23

### Changed
- **A mail draft card is editable the moment it arrives.** No Edit step: `To`, `Cc`, `Subject` and the body
  are fields straight away, and the card carries exactly two buttons — **Send** and **Discard**.
- **Send posts what you typed.** The turn carries the edited headers and body, so the bot acts on your
  version rather than the file's original. `Cc` is omitted when you leave it empty.
- **Discard is local.** It dims the card and sends nothing; the bot's own card file is never touched.
- **Your typing is not overwritten.** Edits live in the card's own state and are only reseeded when the
  document itself changes, so a redraw cannot eat what you are writing.
- A resolved draft stays a receipt (which action was taken, no fields, no buttons), and a draft with no
  `email` block renders exactly as before.

## [0.1.622] — 2026-11-23

### Added
- **Every card kind draws now, not just approvals.** A bot's mail draft arrives as `draft-email` and used
  to fall back to plain text, because only `approval` had a layout. Drafts now show the subject as the
  heading, `To` and `Cc`, and a scrollable preview of the body; `task` cards show a status chip
  (pending, running, done, error, awaiting approval — `status.label` wins when the card sets it) above
  the body and its actions. All three kinds share the same `body[]` blocks: plain text, key/value rows
  and labelled fields, with an empty body drawing nothing.
- **A resolved card says what was chosen.** Once `resolved` is set, the chosen action keeps its tick, a
  "Resolved: …" line names it, and every other button is disabled.

### Fixed
- **A photo from the camera roll attaches.** The host's image route refuses extensions outside its own
  list (png, jpg, jpeg, gif, webp, bmp), and an iPhone shoots HEIC — so picking a photo failed after the
  preview with "unsupported image extension: .heic". HEIC and HEIF are now decoded and re-encoded as
  JPEG at quality 0.85 before upload, ahead of the 8 MB check so the limit applies to what actually
  travels. Anything undecodable passes through untouched, so the host's own reason is what you see.

### Changed
- **Card reads are keyed to their message.** The read now carries the message id as well as the session,
  so two messages that name the same card keep their own snapshot instead of sharing one row.

## [0.1.621] — 2026-11-23

### Added
- **Agent cards draw natively, on both apps.** A reply that carries a `::card{id="…" kind="…" file="…"}`
  line now draws the card instead of describing it: an approval layout with up to three actions, where a tap
  sends that action as an ordinary turn. The marker line is taken out of the prose, marker examples inside
  fenced code blocks are left alone, and a card that cannot be read says "Card not available" with the
  reply's text still shown. Cards sit after A2UI markers and before genui blocks, and `cards.enabled`
  turns the whole thing off so the marker stays plain text.

### Fixed
- **A reply with CRLF line endings no longer hides its card markers.** Swift treats `"\r\n"` as a single
  character, so splitting on `"\n"` never broke such a message: every marker stayed buried inside one
  enormous line and the prose lost its carriage returns.

### Changed
- **One engine home.** `hermeyd` now resolves the Hermes home that actually holds `profiles/` — `~/.hermes`
  first — instead of adopting the first directory that exists and silently serving a second fleet.
- **Docs, site and README say what the code does.** The bridge era, the removed share extension and scripts
  that never existed are gone; Live Activity, gallery paging, group-chat rename, the macOS build flag and the
  two-number version policy are documented; two routes that were documented as stubs are described as the
  implemented routes they are.

## [0.1.620] — 2026-11-22

### Changed
- **No share-sheet entry.** It cannot work on a sideloaded install: a third-party signing certificate can carry
  an app-group entitlement but cannot provision the group id the extension needs, so the sheet could only ever say
  "no shared storage yet". The extension, the entitlement and the wiring are removed.

### Fixed
- **The expanded Live Activity is no longer an empty black bar.** The expanded island's minimum height is 84 pt,
  which fits one row; asking for a second row while a turn runs collapsed the lower region and left the pill with
  nothing but the bot's name. The bottom row now appears only when the turn has finished — status and a clipped
  line of the reply — so a running turn is name plus timer, and a finished one is name, elapsed and what was said.

## [0.1.619] — 2026-11-22

### Fixed
- **The Mac conversation no longer slides while you read history.** Loading older messages inserts rows above the
  viewport, and the Mac transcript did nothing about it, so everything under the pointer moved down by the height of
  the page. It now holds the clip view's origin across the merge — no animation, released the moment you drag or jump
  to the bottom.
- **The Dynamic Island fits.** The pill spanned two-thirds of the screen and covered the clock: a `.timer` text fills
  the width it is offered, and a compact slot offers all of it. Every compact slot is now size-pinned, the bot's name
  is shortened in code, and a finished turn shows a clipped line of what the bot actually said.
- **The share sheet carries plain files.** A file from Files was refused as "too large" without its size ever being
  read, because the size probe ran before the security scope was opened. Files are carried now, and a refusal names
  the file and the reason.
- **The share sheet says which problem it has.** "Open Hermey once" no longer stands in for "this build has no app
  group" — no shared storage, no bot list yet, and a stale list are three distinct messages, with a Reload button.
- **A reply named by a session the app cannot place re-reads the chat** instead of vanishing until you switch away and
  back.
- **Gallery** closes with a downward swipe on iOS, without disturbing the page swipe or pinch.

## [0.1.618] — 2026-11-22

### Added
- **Share sheet.** Share text, links and images from any app on the phone straight into a bot: pick the bot in
  the share sheet, and it arrives as a message with the files attached, the same way a chosen photo does.
- **Dynamic Island and lock-screen card.** While a bot works on your message an activity shows Hermey, the bot's
  name and a running timer; it closes when the reply lands, and a launch sweeps anything orphaned by a crash.
- **Gallery in the image viewer.** A message with several images opens at the one you tapped and pages through the
  rest — swipe on the phone, arrow keys and chevrons on the Mac — with a "2 of 5" counter.

### Fixed
- **The conversation no longer shifts while you scroll.** Since the host service move, every session attach minted a
  fresh *runtime* id, and the app treated each one as "a session moved": returning to a chat resumed it, replaced its
  rows and moved the content under your hands. Announced ids are translated through the runtime→stored alias before
  being compared.

## [0.1.617] — 2026-11-22

### Fixed
- **A genui card no longer swallows the Mac's scroll wheel.** Scrolling the conversation stopped dead while
  the pointer sat over a card and only resumed once the cursor left it: the card's web view handles scroll
  events itself on macOS, and the phone never had the problem because its inner scroller is switched off.
  The Mac card now hands the wheel to the transcript, which is where it belongs.

## [0.1.616] — 2026-11-22

### Fixed
- **Every A2UI surface in a reply is drawn, not just the first.** A reply carrying several surfaces showed the first
  card and silently dropped the rest, because the text fallback strips every marker — so the surfaces after the first
  had nothing left to render. Both transcript views now place them in order.

## [0.1.615] — 2026-11-22

### Added
- **Agent-driven UI draws in the transcript, on both clients.** A reply that carries an A2UI surface is rendered as
  the surface instead of its raw JSON, with a runtime switch to fall back to text if anything looks wrong.

### Fixed
- **Returning to a chat no longer reloads a conversation the cache already holds.** A captured thread carries the host
  stamp its rows were read at but none of its own, so the sweep read "the host has written since" and forced a resume —
  the "it preloads, then loads again" case, in its real order. The guard now compares the line the host names against
  what the thread actually holds.
- **The Mac build validates the A2UI build plugin non-interactively.** The package ships an SPM build-tool plugin, and
  without `-skipPackagePluginValidation` the macOS build stopped before compiling anything.

## [0.1.614] — 2026-11-22

### Fixed
- **The prefetch and resume fixes are actually in this build.** 0.1.613 was published from `main` while the work sat
  on a side branch, so its release notes promised warming and returning-to-chat fixes it did not contain. This build
  has them: launch warms every bot by resuming its stored conversation and releasing the runtime session it minted,
  and returning to a chat resumes when the host may know more than the cache — "resuming: the host's newest message
  is not known yet" — instead of showing a cache it cannot prove is current.

- **The launch sweep actually pre-warms the chats.** The sweep read every bot's transcript with
  `session.history`, and that call resolves **only sessions the host is already holding live**
  (`_sess_nowait` is a plain `_sessions.get(sid)`; its `4001` says "client should resume the stored
  session"). A `profile` did not help — measured on the live host, a stored id is refused with one
  and without one — so the sweep failed for every bot, eighteen times a launch, and nothing was ever
  warm. Warming is a **resume** now: `session.resume {profile, session_id}` answers in 0.03–0.7 s and
  carries the `messages` itself, one call per bot, walked one bot at a time. A resume registers a live
  session on the host attached to this connection, and such a session is never reaped or LRU-evicted,
  so each one the sweep minted is closed again by the **runtime** id the resume answered with — while
  a session the host was already holding (another window, another device) is left alone, and a turn
  in flight is never closed. The sweep also resolves the conversation from the host *before* resuming
  it, and treats `session not found` as what it is — a stale id, because the host re-minted that
  bot's conversation — by dropping the remembered id and asking once more. What it reports is two
  lines at most: `cache prefetched 17 of 18 conversation(s) at launch (resume 0.1s avg)`, and one
  warning naming the few that failed with their reason
  (`Sources/HermesKit/GatewayClient.swift`, `Sources/HermesKit/GatewayClientActor.swift`,
  `Sources/HermesAppKit/AppModel.swift`).

- **A reply that arrives while you are away is in the thread when you come back.** Returning to a
  conversation inside the cache window kept the cached rows and skipped the resume whenever the
  host's newest-message stamp had not reached the device yet — `nil` compared as "nothing new" — so
  a message the badge already knew about stayed invisible until something else forced a re-read. The
  cache is now kept only when the host is *proven* quiet: its newest stamp is known and no newer than
  the snapshot's, the bot has no unread activity, and the socket named no other session for it.
  Otherwise the snapshot still paints first and the resume runs. A skipped resume says why
  (`no resume: the cache already holds the host's newest message`), and so does one the cache made
  necessary (`resuming: the host's newest message is newer than the snapshot`).

## [0.1.613] — 2026-11-22

### Fixed
- **Prewarm works again.** At launch the app fetched every bot's transcript through `session.history`, which the host
  only answers for a conversation already attached in memory — so all 18 bots failed with "session not found" and the
  list stayed cold until each chat was opened. Warming now resumes each bot's stored conversation, keeps the messages
  and releases the runtime session it minted, so a launch warms the whole roster without leaving agents behind.
- **A reply that arrives while you are in another chat now shows up when you return.** The cache painted first and then
  skipped the resume, on the strength of a timestamp that is simply unknown before the first sweep — unknown was read as
  "nothing new". Returning now resumes whenever the host may know more than the cache does, and says why: "resuming:
  the host's newest message is not known yet".

## [0.1.612] — 2026-11-22

### Fixed
- **The log sheet has visible copy and share controls.** They existed but lived in a toolbar, and macOS's
  sheet presentation drew only Close and Refresh there, so the sheet showed no copy at all. Copy and Share are
  now in the sheet body beside the entry count: *Copy shown*, *Copy all* (including lines a paused tail is
  holding back) and *Share log*, each with a receipt that says how much was copied — "Copied 214 lines shown".

- **View log can be copied, counted and sent.** The Mac sheet's Copy, Share and Clear buttons were
  `ToolbarItem`s, and the system's sheet chrome dropped them: the owner was looking at a sheet whose
  only buttons were *Close* and *Refresh* while the copy code sat in the file. Copy, share and clear
  are now controls in the sheet's own body, under the filter row, as *Copy shown*, *Copy all*,
  *Share log* and *Clear* — one row on the phone and on the Mac. *Copy all* reads the log itself
  rather than the feed, so the lines a paused tail is holding back go with it; the entry count is
  replaced for 1.6 seconds by what actually happened (*Copied 214 lines shown*), and never by a bare
  *Copied* when nothing was written. Log rows are selectable, and *Share log* hands the same text to
  the system share sheet so the phone can send it to Messages or Mail
  (`Sources/HermeyUI/ClientLogView.swift`).

- **The service stops reading a dashboard flag as a statement about its own socket.** `hermeyd` asked
  `/api/health` whether the engine wanted a token and read `auth_required: false` as "none needed".
  That flag describes the dashboard's OAuth gate: a loopback `hermes serve` answers `false` while its
  `/api/ws` still demands the per-boot session token and refuses a tokenless upgrade with `403`. Every
  relay, RPC and display socket therefore failed with `403 Forbidden` against a stock v0.23.0 engine.
  The probe now asks the socket itself — one tokenless upgrade, accepted → send nothing, `401`/`403` →
  send the token, anything else → send it as before — and boot and `status` both name the evidence
  instead of quoting the flag.

## [0.1.611] — 2026-11-21

### Added
- **Arrange bot categories on the phone.** Long-press a group heading, or use the new ⋯ menu at its trailing
  edge; the verbs grey out at the ends. The host stores the whole arrangement, so the order is the same on
  every device.

### Fixed
- **A refused category move no longer looks like a successful one.** The Mac's menu called the move through
  `try?`, so a write the host refused simply appeared not to happen. It now says "Category not changed".
- **The vision model row shows the configured model instead of "auto".** Hermey read the flat
  `auxiliary.vision_provider` key while the engine and both shipped configs use the nested
  `auxiliary.vision.provider`, so the setting always looked unset.

## [0.1.610] — 2026-11-21

### Added
- **Full screen in the shared computer, on both platforms.** The pane's ⤢ hands the Mac's *window* to full
  screen and drops the header, status bar and safe-area inset on the phone. Either platform keeps one floating
  bar — take-over / hand back, zoom −/+, the level, Fit, exit — and the picture zooms 1×–5× and pans, clamped to
  its edges, with take-over clicks landing on the right framebuffer pixel at any zoom. `Esc` exits.

### Fixed
- **The full-screen button actually moves the window.** Turning full screen on toggled the window without
  adopting `.fullScreenPrimary`, which macOS accepts and then ignores: the pane grew, the menu bar, dock and
  traffic lights stayed, and nothing said why. The behaviour is adopted first, and the request and any refusal
  are logged with the window's style mask.
- **Looking a conversation up no longer changes the selected bot.** `endlessSession(for:)` selected the bot as a
  side effect, so background readers could move the user's screen — reported as the selection jumping between
  bots mid-conversation. A lookup now returns before anything is selected.
- **Release notes reach the update dialog.** The publisher read `--notes` at six call sites and the release
  script always passed a non-empty placeholder, so the changelog could never be used. One resolution now feeds
  the release body, both manifests and the Sparkle feed's description, clipped to 4000 characters.

## [0.1.607] — 2026-11-20

### Added
- **The shared computer goes full screen, and can be zoomed and panned while it is there.** The pane's
  own arrows now hand the *window* to full screen on the Mac (the green button's behaviour, with the
  pane falling back into its panel if you leave full screen that way, and `Esc` as the third way out)
  and drop the header, status bar and safe-area inset on the phone; either platform keeps one floating
  bar carrying take-over / hand back, zoom −/+, the level, Fit and the exit. The picture zooms 1×–5×
  and pans — trackpad pinch about the pointer, two-finger scroll or ⌥-drag on the Mac, pinch and
  two-finger drag on the phone — with the pan clamped to the picture's own edges and take-over clicks
  still landing on the exact framebuffer pixel at any zoom (the page's CSS transform is divided back
  out by the patched `clientToElement()`, guarded by `Tools/verify/novnc_zoom_pan.mjs`).

## [0.1.606] — 2026-11-20

### Fixed
- **A bot's window follows its conversation when the session id moves.** The host mints a runtime
  session id per attach and a new one when a conversation starts, while the app stores the durable
  id — so an event could name the conversation on screen by a name that window had never seen. Every
  branch of `apply(_:)` returned early on that mismatch: the sidebar updated its preview and raised
  the unread badge (the message *had* arrived) and the open transcript refused to draw it, which is
  the reported "cody has an unread of 1 and cody's window does not show it". A content event for the
  bot on screen now follows the conversation — one `session.resume`, then paint — while a session
  this launch has attributed to another bot is still only counted (`Sources/HermesAppKit/AppModel.swift`).

- **A badge the open conversation cannot clear is gone.** When the transcript on screen is current
  for a bot, that bot's dot and count are dropped and its read mark moves to the host's own newest
  stamp, so a reply that is *visible* can no longer leave a number behind it.

- **Only navigation moves the screen.** `endlessSession(for:)` resolves *and selects*; a background
  reader using it is what made the last caller win. `conversationID(for:)` is the pure lookup (pin,
  then the host's canonical Bot Chat, then the remembered id) that touches no published state and
  sends no resume, and every selection `endlessSession` does make is now logged.

## [0.1.604] — 2026-11-20

### Fixed
- **A bot's window can no longer show another bot's messages.** The model holds one transcript for
  whichever bot is on screen, and opening a bot awaited `session.resume` before writing it with no
  record of which open was being written — so switching bots while that resume was in flight landed
  its rows in the window of the bot the user had moved to, sometimes corrected by the next event and
  sometimes stuck until a relaunch. The open now captures `botEpoch` before its first await and
  discards an answer that arrives after a switch, and the transcript carries `transcriptOwner` so any
  write of rows states whose they are and is refused when the answer disagrees — a guard in the
  model, because no view can tell which bot it was handed (`OpenGenerationTests`).

- **A chat that stops answering now says which side went quiet.** Nothing recorded how long the wire
  had been silent, so "it gets stuck sometimes" could not be told apart from a host that had simply
  stopped talking. `AppModel` keeps the last socket event and, on the sweep's clock, logs one line
  when a turn has run 45 s with no frame at all. A transcript replacement whose first row changes —
  the scroll jump — records the row it replaced, so that report has an anchor too.

## [0.1.603] — 2026-11-20

### Fixed
- **A cold start opens the conversation instead of a banner.** The first `session.resume` after a
  launch could meet a socket that was still coming up (or one a previous turn left dead), and the app
  reported that transport failure as *"could not open the conversation: … Software caused connection
  abort"* — with nothing retrying, so the only cure was to leave the bot and come back. A resume that
  failed on the transport now dials once, ahead of the reconnect backoff, and asks again; a resume the
  host *refused* (`4001`/`4007`) is untouched, because replacing a forgotten id is the one case where
  the retry would be a lie (`TransportFailure`, `TransportFailureTests`).

- **The keyboard opens on the first tap after a cold launch.** The composer is disabled until a
  resume lands, and a disabled field never becomes first responder — so the tap that a user makes
  while a bot is opening was recorded nowhere and the keyboard only appeared on a second tap, seconds
  later. The composer now remembers a tap that arrives while it is disabled and takes the caret on the
  update that enables it; the phone's conversation owns that `@FocusState` itself, so the tap it
  catches while opening is honoured the moment the session is interactive. A third path — a tap on the
  card's own padding — goes through the same request instead of being swallowed.

- **A message no longer arrives seconds after the notification for it.** The banner and the message
  travel different paths: the sweep that finds a reply is an HTTP read, the transcript needs the
  WebSocket, and a socket in backoff sleeps up to 30 s between attempts with nothing able to shorten
  the pause. `GatewayClient.retryNow()` ends that pause and dials immediately (re-arming the ladder if
  the forced attempt fails), and the app calls it from the notification path, from returning to the
  foreground, and from a resume that died with the socket.

- **A bullet, quote or heading containing a pipe is text again, not an empty table.** Allowing a
  blank header row (so `| | |` above `|---|---|` renders as GFM's blank-headed table) matched the
  header on cell *count*, so `# a | b` above `--- | ---` became a two-column table with no headings
  and the line itself disappeared. Only a row made entirely of pipes and spaces may stand in for a
  header (`MarkdownTableParser.isBlankRowLine`), which is the shape the empty-header case actually is.

## [0.1.594] — 2026-11-20

### Added
- **A bot logs in without ever seeing the password.** The bot asks for a *card* — which sign-in method
  (choice), a username/password or a one-time code typed by the owner (secret), or permission to use a
  saved connection (confirm) — and the value travels app → bridge → the page, never into the
  transcript, the model's context or a log. Every route answers by site and kind and never by value, a
  card is single use, in memory only and dead after two minutes
  (`Bridge/hermes_bridge/credentials.py`, the promise is `docs/CREDENTIALS.md`). The fill lands in the
  bot screen's own Chromium through its DevTools port — a stale `DevToolsActivePort` is refused rather
  than trusted, and values go in through the native setter so a React form does not keep believing the
  field is empty — or through the **Hermey Sign-in** extension, which holds a loopback socket to the
  bridge and can therefore fill a browser the owner started themselves (`browser-extension/` holds the
  extension's source; stable Chrome 137+ accepts `--load-extension` and loads nothing, so the browser
  has to be Chrome for Testing or Chromium). Both apps draw the three
  cards, and both get the Composio connection screen — six account lookups run together instead of one
  after another, 2.41 s → 0.82 s measured on the host, and a failure shows the underlying error
  instead of one generic sentence.

## [0.1.577] — 2026-11-19

### Changed
- **CI now scans the repository's history, not just the working tree.** `secret_scan.sh` cannot see a
  credential that was committed and later removed, and this repository is public, so its history is
  published too. The hygiene job checks out full history and runs `Tools/ci/secret_scan_history.py`,
  which walks every reachable blob once and prints a masked prefix, length and fingerprint rather than
  the value — a log that reported the finding must not become the leak.

## [0.1.573] — 2026-11-18

### Added
- **Settings → Computer shows whether the agents can reach this Mac.** One row: *Installed*,
  *Update available*, *Not installed*, *Yours* or *Unavailable*, with the skill version, a button that
  re-runs the host's installer, and a red line when the command the skill points agents at is missing
  from the host. *Yours* means the owner wrote a skill by that name, so the host leaves it alone;
  *Unavailable* means the host did not answer, which is deliberately not the same claim as *Not
  installed*. It reads a new read-only `GET /v1/local-computers/skill`; installing stays on `POST`, so
  looking at the row can never write to the host.

- **Every bot knows how to reach the owner's Mac, without being told.** The local-computer executor
  was only useful to a bot that already knew the CLI existed — the rest tried SSH and failed. The
  bridge now ships a `mac-local-computer` skill inside the package, writes the CLI to
  `<state>/bin/local_computer.py` where it survives the installer deleting its checkout, and renders
  the skill with that real path and this bridge's URL on every start. It lands in the shared skills
  dir when Hermes has one (one copy, every bot, including bots created later) and otherwise in the
  install home plus every `profiles/*/skills`. A file of the same name without the
  `managed_by: hermey-bridge` marker is the owner's and is never overwritten;
  `POST /v1/local-computers/skill` re-installs on demand. The skill is written as the playbook a bot
  needs, not a man page: check the Mac is connected first, argv-not-shell, `observe` before any
  `click`, the 30-second observation rule, the single global GUI gate, and a failure table that maps
  every bridge error to what to do about it. `ReadWritePaths` in `setup/install.sh` grows to include
  the skills dirs, because a sandboxed bridge cannot write a skill it is not allowed to write. The
  file is only rewritten when its content actually differs from the template (an identical one is
  untouched), and a bot that hand-edited it keeps its words: the superseded text is left beside it as
  `SKILL.md.previous` rather than being silently replaced on the next start.

## [0.1.515] — 2026-11-16

### Added
- **A busy bot face performs now.** Between the acting it already had, every busy state — working,
  thinking, reading, writing, using the computer — jumps and flips: a crouch and a leap with a
  squash-and-stretch landing, then next beat a full 360° roll or an out-and-back 180° twist,
  alternating direction, one stunt every ~2.6–3 s. The body is punctuation and the eyes are the
  acting: saccades on their own faster clock (a glance every ~0.9 s, a two-step double take every
  fifth), each dart a 60 ms move and a hold, and a squint on a slower one still. Idle keeps its
  float, waiting holds its look at you, and error rests: a backflip there would be a lie. Stunts are
  a pure function of the clock and the bot's own phase — two faces never jump in lockstep, a
  backgrounded window stops them, Reduce Motion and the Appearance switch still stop everything, and
  the leap is capped in points (2.6 pt at 16 pt, 4.8 pt at 96 pt) so a face in a row never draws
  over the text beside it. No new layers, paths or effects: the same 30 Hz timeline, ~20 more numbers
  per frame (`BotAvatarPerformance`, tests in `BotAvatarPerformanceTests`).

### Fixed
- **A reply the list and the notification announced is in the chat when it is opened.** The row, the
  dot and the banner come from the sweep that reads every bot's newest message from the host; the
  chat comes from a resume — and opening a bot you had left within the last two minutes skipped that
  resume entirely, on the assumption that anything new would arrive on the live socket. It doesn't: a
  reply for a bot that is not on screen is dropped by the model, not buffered, so the chat opened on
  the strength of its own banner showed the moment before the reply and asked the host nothing. The
  cache now yields when the socket has named a session that is not on screen, or when the host's
  newest message for that bot is newer than the one the snapshot contains — both host-clock facts, so
  a device with a fast clock cannot pin itself to its cache. An idle *open* conversation is also
  re-read when a sweep sees the host has written, which covers the messages that produce no socket
  event at all: another device's turn, an agent posting outside a run, a bot-to-bot transfer. Nothing
  new still comes from the cache, instantly (`StaleConversationTests`).

## [0.1.477] — 2026-11-16

### Changed
- **The bot list and the Mac sidebar no longer have a loading state of their own.** "Loading bots…",
  "Looking for bots…", "FINDING BOTS / Asking the host which bots it serves…" and their spinners are
  gone: the launch screen covers the pre-roster window instead, and a spinner behind a splash was a
  placeholder for a placeholder. What remains is what can still be true once the gate opens — a failed
  host, a host that is not connected (with its own Connect button), or a host that answered with no
  bots. Nothing in either shell renders a pre-roster placeholder in the launch path.

### Added
- **A launch screen, and one honest answer to "is the app usable yet?".** Both shells now open
  onto a still `BootScreen` — the active theme's canvas with the house face in the middle, 108 pt,
  no motion at all — and `LaunchReadiness` (in `HermesKit`) is the only thing that decides when it
  goes away: gateway connected, roster answered, the selected bot's sessions answered. A host that
  never answers leaves through its **12 s deadline** into the app's own connect/pair UI instead of
  holding someone on an animation; a failed socket and an unpaired install hand off at once. The
  gate is `LaunchGateView` (in `HermesAppKit`), wired in both `WindowGroup`s, and the fade out is
  the reference's own 180 ms. The static launch screen iOS paints before our code runs is pinned to
  Midnight's canvas (`UILaunchScreen` → `LaunchBackground`), so there is no white frame first — iOS
  cannot animate that surface, and it cannot follow a runtime theme either.

## [0.1.473] — 2026-11-16

### Changed
- **One face for a bot, drawn the way the reference draws it.** The eight shipped bodies, the eleven
  palette colours and the reference's hash replace the sixteen hand-drawn silhouettes and twelve
  swatches: every surface that draws a face — the bot list, the chat header, the transcript's
  working row, the drawer, the bot panel, the pair sheet, group chats and the banner icon — now uses
  one `BotAvatarView`, and the old `BotFace` / `BotIcon` / `BotSilhouette` / `BotFaceSpinner` types
  are gone. What a bot is *doing* is no longer guessed per view: `BotActivityTracker` reduces the
  gateway's own tool and reasoning events to one of the reference's eight activities per bot, so a
  row you are not reading still says `reading` or `computer` while that bot works.

- **The icon override is the reference's own value, `#RRGGBB::shape_N`.** The picker offers the
  eight bodies and the palette, previews the choice live, and stores one string in the same field;
  a face chosen by the previous build migrates rather than vanishing.

- **Compaction is the host's job, at its own `compression.threshold`.** Hermes already compacts at
  the start of a turn when the context nears the model's window, so the app no longer second-guesses
  it: the client-side auto-compact trigger and the `hermes.autoCompactTokens` threshold — and the
  field in both Settings screens — are removed. "Compact now" stays the one path the app owns.

- **⌘F toggles the in-conversation search bar.** It used to only open it, so a second press did
  nothing; the same key now closes it, clears the field and hands the scroll position back. A search
  opened from a bot-list finding still arrives pre-filled and is never a toggle.

## [0.1.467] — 2026-11-16

### Changed
- **No borrowed names anywhere in the source.** The design-system module is `HermeyUI` (was a
  third-party app's name), its controls are `HermeyButton` / `HermeyIconButton` /
  `HermeyModelLabel` / `HermeyChatText`, and the two house palettes are **Midnight** (default) and
  **Graphite**. A stored theme id from before the rename resolves forward through
  `ThemeCatalog.supersededIDs`, so nobody is silently repainted; the palette is unchanged.

### Fixed
- **The Mac window is edge to edge at the top, the way Midnight is.** `.hiddenTitleBar` removed the
  title bar but not the inset that stood where it was, so both panes began ~32 pt down and the
  transcript was clipped against that line — the strip read as a title bar and the first visible
  line was sliced through its glyphs. The panes now start at the window's own top edge, the pill sits
  on the traffic lights' line as it was always meant to, and the transcript dissolves under it
  instead of stopping dead.

## [0.1.442] — 2026-11-15

### Added
- **A bot's conversation is now the host's own Bot Chat, so the phone, the Mac and the official app
  read and write the same thread.** Hermey used to keep its own idea of "this bot's conversation" —
  one id in the bridge's `bot_sessions` row plus a per-device cache — which made the two Hermey
  devices agree with each other and with nothing else: a routine's report, another bot's DM, or
  anything typed in Desktop, the TUI or `hermes -p <bot> chat -c "Bot Chat"` landed in a conversation
  Hermey never showed. Hermes already has that conversation: the session titled exactly `Bot Chat`,
  created hidden, resolved by name on every open. Hermey now opens **that** session.
  - On open it asks the host (`profiles.list` → `canonical_session`) and resumes the live
    compression tip rather than the registry row, so rotation compaction cannot leave the app
    following a conversation that stopped moving.
  - A bot with no Bot Chat but with an existing Hermey conversation **adopts** it: the conversation
    is opened and named `Bot Chat`, so history already on the device becomes the shared chat instead
    of being stranded behind a fresh empty one. Only a bot with nothing anywhere gets a new one,
    minted exactly as Desktop mints it (`title`, `hidden`, `follow_profile_config`).
  - Two failures that mean "the canonical chat exists already" are handled silently: a title
    conflict re-reads the host and opens the row that holds the name (never a second chat beside it),
    and a host too old to accept a titled create falls back to a plain one. Every identity read fails
    open — a host that cannot be asked leaves the device on its cached conversation, and nothing
    about that leg is shown as an error.
  - "Reset conversation" now retires the Bot Chat the way Desktop does (`session.archive`, keeping
    the history) and the next open mints its successor, so reset means a new shared chat rather than
    a private one.

## [0.1.346] — 2026-11-14

### Added
- **The bot faces have light and motion** (#100, tiers one and two): a highlight from above, a
  shade below and an inner rim inside the silhouette, then a slow breath, a blink every few seconds
  and a squint while working. Reduce Motion turns the motion off, and faces under 18 pt keep still.

- **A new app icon in the same family**: the melted-corner face, lit, on the app's dark plate, drawn
  by `Tools/release/make_app_icon.py` from the same geometry as the roster.

## [0.1.343] — 2026-11-14

### Added
- **Model has its own row in the bot's panel on the Mac**, with the catalogue out of Bot settings:
  dozens of providers sat between the description and the delete verb.

### Fixed
- **The computer takes the bot panel's place on the trailing edge** — the pane whose row opens it.
  It used to add a third pane with the window grown to fit it, then briefly took the sidebar's slot.

- **Escape only answers in its own window.** With Settings or a sheet in front, Escape closed the
  sidebar behind it; the bot panel's own Escape still closes the panel, and a text field keeps the key.

- **The Settings window closes with Escape and with a click outside**, like every other surface.

- **The bot list sits 16 pt clear of the top edge** (6 was not enough: the selected first row still
  dissolved into the fade).

## [0.1.339] — 2026-11-14

### Added
- **Delete a bot from its own settings, on both shells.** It used to live only under Manage bots —
  a list of switches, which is where you go to hide a row, not to remove one. It is the last section,
  alone, and asks once.

- **Escape closes the topmost pane on the Mac**: full-screen computer → computer pane → bot panel →
  sidebar, in that order. A text field keeps Escape for itself, and a sheet keeps its own.

### Fixed
- **The sidebar's search field drops in *under* the row** instead of replacing it. In place, the
  field took the traffic lights' line and blended into the window's chrome.

- **The chat pill sits a few points off the window's top edge**, and the roster starts a little
  lower, so a selected first row is not half-faded before the list has scrolled.

- **"Use its initials instead" is gone from the add-bot sheet** — the screen exists to give a bot a
  face, and the row asked people to opt out of it.

- **"Show reasoning" off now hides reasoning, including what is already in the history.** The switch
  only gated the *live* reasoning block, and the client synthesises a reasoning row when a turn ends
  — so the text disappeared while it streamed and came back with the answer. Row visibility is one
  rule now (`TranscriptVisibility`), applied to both shells.

## [0.1.332] — 2026-11-14

### Fixed
- **The unread count no longer lags the banner.** The number travels in the same answer as the
  preview, but it is a *snapshot*: the bot list opens four or five reads inside three seconds, and a
  whole-map replace let a slower or failed answer put the count back to zero until the next 25 s
  sweep. A reply now puts a floor of one under that bot's count the instant the banner goes up (the
  next read replaces it with the host's exact number), only the newest read may set counts, a failed
  read leaves the last answer standing instead of emptying every badge, and a sweep already open is
  joined rather than repeated.

## [0.1.328] — 2026-11-14

### Fixed
- **The unread count is back on every bot's face, and the row's beacon with it.** The roster restyle
  of 2026-11-13 replaced both indicators with one static dot on the theory that the app-icon badge
  was enough — it is not: that number needs the app closed to be read. Both shells now show what was
  asked for: a numeric capsule on the avatar (how much is waiting, `99+` at the ceiling, nothing at
  zero) and the breathing beacon at the row's trailing edge (something is).

- **A reply in another chat raises a banner again while the app is open.** The phone was dropping
  every foreground notice, so a phone sitting in one bot's chat learned about a reply from another
  bot nowhere. The decision already belongs to `ReplyNotificationPolicy`, which refuses the bot whose
  transcript is on screen and any bot the user quieted — the shell now only delivers.

- **A read mark is written from the host's clock, not the device's.** Every unread comparison is
  against host timestamps, so a phone whose clock ran even a minute fast wrote a mark in the host's
  future and then never lit that bot again. Both doors that mark a bot read now use the host's newest
  message for it.

## [0.1.324] — 2026-11-14

### Added
- **What a bot *is*, in one place: its portrait, its soul, and its memory.** The bot's own page has
  two new rows — **Soul** (its `SOUL.md`, editable) and **Memory** — and Bot Settings owns the three
  identity verbs together: **Bot icon**, **Soul** and **Memory**, beside the description. The icon
  and the soul used to be reachable only by long-pressing the bot's row, which is a gesture nobody
  discovers; the long press is down to what acts on the *row* (settings, pin, hide).
  - **Memory is what it carries into every turn**, and no screen in either app showed it before: two
    documents, `MEMORY.md` (its own notes) and `USER.md` (who you are and what you prefer), each
    with its character count, since that text is replayed into every turn. Read-only — the agent
    maintains those files with its own memory tool, and a text view in a viewer is the wrong place
    to break its rules. A bot that has remembered nothing says so; one whose file could not be read
    says that instead, because the two are different facts.
  - The Mac reads the same two documents from bot settings, from the same shared sheet.

- **A Library file can leave the app.** Long-press a document (or swipe it) on the phone and the
  system share sheet takes the file itself — AirDrop, Messages, Files — with the open document
  offering the same verb in its toolbar. On the Mac the document view writes a copy wherever you
  pick, which also works for a kind of file the viewer will not preview.
  - It shares the *bytes*, not a link: every bridge URL sits behind a single-use device ticket, so a
    URL handed to another app would be dead before it was opened. The staged copy is deleted as soon
    as the share sheet closes, and the file name is reduced to one path component first.

## [0.1.319] — 2026-11-14

### Fixed
- **The bot list's top edge, and the conversation's search field.** The "CHATS" label is gone — it
  said what the rows already were and cost a line between the bar's two buttons and the first bot,
  which now sits closer. The list fades out under the bar instead of meeting it with a hard seam:
  a row scrolling up dissolves into the canvas before it reaches the buttons. And "Search
  conversations" no longer opens a field drawn bare onto the transcript — the search bar is a glass
  pill, the same material as the bot pill above it.

## [0.1.316] — 2026-11-14

### Added
- **Routines: what a bot runs on its own, with a switch beside each one.** The bot page grew a
  Routines row (the Mac's bot panel has the same row) that lists this bot's scheduled jobs — the
  name, the schedule in the host's own words, when it next runs, and how the last run went, including
  the error text when one failed. Each row carries a switch that really pauses or resumes that job on
  the host, so it survives a relaunch and applies to every device. A one-shot that has already run
  says **FINISHED** instead of offering a switch, and a failed run says why rather than only that it
  failed. The list is read from the scheduler every time it opens: a cached copy could draw a routine
  as running that was paused on the desktop last week.
  - No prompt text crosses the wire: a routine's prompt is the bot's own instructions, often long and
    private, and a list of *when this bot runs* does not need it back.

- **Three rows on the bot page say what they open.** *Workspace* is now **Library** (it opens this
  bot's files; "workspace" is the developer's word for the folder the agent works in), *MCP servers*
  is **MCP**, and *Search* is **Search conversations**, which says the scope out loud. The Mac panel
  uses the same three words, and both screens behind those rows carry the new titles too.

## [0.1.198] — 2026-11-13

### Added
- **A banner and a badge when a bot replies in a chat you are not reading.** The bot list already
  had its own counts; nothing reached the operating system. Now a reply on a bot that is not on
  screen raises a notification and puts a number on the Dock tile (macOS) or the app icon (iOS).
  One switch turns it off, and any bot can be quieted individually — a quieted bot still counts on
  its row, it just never buzzes. A chat that is on screen never notifies: its transcript has
  already said it.
  - **macOS is the complete version.** The app keeps running while you are in another app, so the
    banner arrives as soon as the bot list's sweep sees the reply, and tapping it opens that bot.
  - **iOS is honest about its ceiling.** While the app is running, banners are immediate. Once iOS
    suspends it the socket is gone, so the phone learns about a reply through a background refresh,
    which iOS schedules — typically tens of minutes, not seconds. Instant delivery there needs an
    APNs entitlement a sideloaded personal-team build cannot carry.

## [0.1.191] — 2026-11-12

### Fixed
- **Compacting no longer fails when the phone goes to sleep.** A compaction is 2–3 minutes of *host*
  work (measured 74 s, 123 s, 163 s here) and iOS tears the socket down the moment the app leaves the
  foreground — the bridge logs `client_closed` 1001 about 200 ms after the request, and the app then
  told you "could not compact — The operation couldn't be completed. Software caused connection
  abort" while the host was still working. A lost answer is no longer treated as a refusal: the state
  stays "compacting… the host keeps working while the app is away", nothing can start a second one,
  and the next transcript the host hands back settles it — "conversation compacted" if it changed, and
  an honest "compacting did not report back" once five minutes have passed with no reconnect. A real
  refusal still says so, and an errno never reaches the screen as the reason.

## [0.1.187] — 2026-11-12

### Fixed
- **Minimising the app no longer blanks the chat, and coming back lands at the newest message.** A
  foreground sends `gateway.ready` again, and the answer used to be a fresh `select()` — which empties
  the transcript before it asks the host anything and then replaces every row after a new layout pass.
  On a long thread that was a blank pane for the whole host read (measured ~4 s at 2,500 rows) and a
  scroll view that kept its old offset, so the reader came back somewhere in the middle. A reconnect
  now re-reads **in place** (`refreshTranscript`: no clearing, no reset turn state, rows replaced when
  the host answers, a failed read leaves the screen alone) and bumps `transcriptReloads`, which the
  chat turns into "land at the end".

### Changed
- **The phone's conversation menu is a page you swipe in from the right edge.** The bar's ⋯ is gone
  from a chat by instruction: a swipe in from the trailing edge opens the same verbs — Computer,
  Workspace, Skills, MCP servers, Search, Settings, Compact (with its running state), Mark all as
  read, Speak replies, Reset chat — as a full-height panel with a dimmed conversation beside it.
  Swipe right or tap outside to close. The gesture is measured (28 pt in from the edge, leftwards,
  more horizontal than vertical) so a diagonal scroll never opens it, and the transcript's own drag
  handler skips it, so an edge swipe is not read as the reader parking the scroll. The **bot list
  keeps its ⋯**, which is what he asked for.

## [0.1.184] — 2026-11-12

### Fixed
- **Compacting now says it is running, on both apps.** The verb always worked: the bridge log shows
  `session.compress` answering `ok` after **74 s** and **163 s** on two real runs. Neither app drew
  anything for those minutes — the menu closed on tap, `isCompressing` was set but rendered nowhere,
  and the Mac's outcome note sat behind a 460 pt width breakpoint — so a compaction that succeeded
  looked exactly like a dead button. Now a `compacting…` chip with a spinner appears in the Mac header
  (and the phone's strip, which is always on screen), the compact button becomes an hourglass and
  refuses a second tap, both menus keep the verb visible as *Compacting…*, and the outcome chip is
  drawn at every window width. The phone's item was also disabled by a session id the view had not
  learned yet, though `compressNow` opens the conversation itself.

- **Compact does something now, on both platforms.** The button asked the host to compact a session by
  its *stored* id; the host addresses sessions by the *runtime* id, which this process only learns from a
  resume. A conversation restored from the last launch therefore answered `4001 session not found` — and
  that error went to a field no view renders, so the button looked dead. It now opens the session first
  and retries once, and a refusal (including "session busy — stop the reply first") is written into the
  header notice instead of vanishing.

- **A long chat no longer opens on a blank pane.** Measured on a real 2,503-row conversation: a resume
  costs the host ~4 s. The rows this process already has are now painted immediately and replaced by the
  host's answer when it lands, so returning to a chat is a refresh rather than a wait. Memory only — the
  host stays the authority.

- **CI stopped filling the account's Actions storage.** The plan includes 500 MB shared by caches and
  artifacts; the repo was at 100% with 1.4 GB of DerivedData caches and 214 build artifacts kept for 90
  days. Caching is gone from the workflow (`.build` and DerivedData are hundreds of megabytes a key),
  uploaded artifacts now expire in two days, and the repo's artifact/log retention is set to 3 days. A
  release still publishes from the artifact within minutes of the run finishing, so nothing about
  shipping changes — builds are simply slower.

- **The bridge is a managed service again, deployed from this repo.** The unit pointed at an older
  tree (`/opt/hermes-apps/Bridge`, system `python3`) while the running process came from
  `/opt/hermey/venv`, so a restart would have silently run different code — and its sandbox
  (`ReadWritePaths=/var/lib/hermes-bridge`) did not match the database the deployment actually uses.
  The unit now runs the venv, with `/var/lib/hermey` and the profile tree writable, `Restart=always`,
  and its state directory named in `bridge.env`, so paired devices survive a restart. Deploys are one
  command: `Tools/release/deploy_bridge.sh` installs `./Bridge` into that venv and restarts the unit.

### Changed
- **Loading a chat no longer queues behind duplicate requests.** One app launch was measured posting
  `profiles.list` twice, `session.list` five times and `model.options` three times inside three
  seconds — the last of those answering only after 3.7 s — and a reconnect repeated the burst. The
  gateway answers them one at a time, so the transcript waited on work nobody asked for. `GatewayClient`
  now collapses identical in-flight reads into a single round trip (`performRead`, keyed by method and
  params), remembers the model catalogue for two minutes because it costs the host seconds and changes
  only when the model does, and forgets everything it remembered when a write invalidates it
  (`profiles.configure`, `model.save_key`, `session.compress`). A refusal is never remembered.

## [0.1.171] — 2026-11-11

### Added
- **The Mac has the three per-bot panels the phone got.** ⋯ → **Workspace…** opens a sheet with the
  documents on the left and the document on the right — same viewer rules, same read-only rule: text in
  a monospaced reader, PDFs in `PDFView`, images at full size, and "no preview for this kind of file"
  instead of a blank pane. **Skills…** and **MCP servers…** are the same two lists with switches, read
  from the same host calls as the phone. All three share the window's single modal route, so opening one
  closes the others rather than queueing a sheet behind a sheet.

## [0.1.168] — 2026-11-11

### Fixed
- **The Skills panel now lists the bot's real skill index, not its own folder.** `profiles.describe`
  reports only the skills installed inside a bot's profile directory — one or two on this host — while
  the bot actually draws on the shared library (236 skills across 25 categories here). The panel merges
  the host's filtered hub list with the profile's own entries, so a skill this host cannot run shows as
  off rather than missing.

- **The bridge lets a device flip those two lists, and nothing else.** `disabled_skills` /
  `enabled_mcp_servers` are now accepted by `profiles.configure` from a paired device — names only,
  capped at 500, each matching `[A-Za-z0-9][A-Za-z0-9._-]*`, with `enabled_toolsets` and `ui_meta` still
  host-only. `skills.manage` is allowed for `action: list` alone; an `install` from a phone is refused
  before it reaches the gateway.

## [0.1.164] — 2026-11-11

### Added
- **Skills and MCP servers, per bot, from the ⋯ menu.** Two new panels list what a bot may reach for —
  its skills under *Skills*, its MCP servers under *MCP servers* — each row a switch. Flipping one
  rewrites that bot's own config on the host, so it survives a relaunch and applies only to that bot:
  a disabled skill leaves the bot's index entirely (it cannot be called by name either), and a disabled
  MCP server stops being started for it. `profiles.configure` **replaces** both lists wholesale, so the
  app sends the complete set computed from `profiles.describe` — sending a one-item delta would silently
  switch off everything else the bot had.

## [0.1.160] — 2026-11-11

### Added
- **A workspace, with a viewer.** The ⋯ menu in a conversation now opens the bot's workspace: the
  documents it prepared, and the files you sent it, in one list with sizes and ages. Tap one and it
  opens — text as text, PDFs in a real PDF view, images at full bleed. Anything that cannot be laid out
  from its bytes (`.docx`, `.xlsx`) says so plainly instead of showing a blank page, and the list is
  strictly read-only: a stray gesture cannot tidy away a document a bot is still working on.
  The bridge grew `GET /v1/workspace/<profile>` and `GET /v1/workspace/<profile>/file?path=`; both are
  device-authenticated, refuse symlinks, refuse traversal, and serve byte ranges so a PDF can page.

## [0.1.155] — 2026-11-11

### Fixed
- **The chat no longer flickers while a reply streams, and scrolling up while a bot is working stays
  put.** Both had one cause: every streaming change scrolled the transcript, so a reply arriving at
  tens of tokens a second re-laid out the view tens of times a second, and the drag was overridden by
  the next token. Scrolling is now coalesced to one in flight at a time, and "at the bottom" comes
  from a measured distance rather than from a sentinel row appearing — with the reader's own intent
  (`followsStream`, set false the moment a finger drags) deciding whether a token may pull the view
  down at all.

## [0.1.152] — 2026-11-11

### Fixed
- **The macOS download no longer routes through GitHub's release CDN.** That CDN stalls mid-transfer
  on some networks — the transfer starts and stops making progress while the file is otherwise fine.
  CI now publishes the image to a small Pages repo as well, and the site links *that*: a plain `200`
  with a `Content-Length`, `accept-ranges`, and no redirect in front of it.
  <https://macblizzard.github.io/hermey-downloads/Hermey-macOS-unsigned.dmg> The release asset is
  still attached for anyone who prefers it.

## [0.1.149] — 2026-11-11

### Fixed
- **The Mac app launches on Apple silicon again.** CI built with `CODE_SIGNING_ALLOWED=NO`, so the
  universal binary carried no code signature at all — and an arm64 binary with no signature is not
  merely untrusted, the kernel refuses to execute it and macOS reports the app as **damaged**, which
  `xattr` cannot fix. The build now ad-hoc signs (`codesign --force --sign -`) before packaging, then
  mounts the finished image and verifies the signature and the `/Applications` shortcut from *inside*
  the artifact that gets uploaded. Ad-hoc needs no certificate and changes nothing about Gatekeeper's
  verdict: the first-launch quarantine step, and the `xattr` line, stay exactly as documented.

## [0.1.146] — 2026-11-11

### Changed
- **One Mac artifact: the `.dmg`.** The zip was a wrapper around the same `Hermey.app`, so CI now
  builds only the disk image and the release publishes only it. `publish_altstore.py` and the shell
  wrappers dropped `--mac-zip` in favour of `--mac-dmg`.

- **The unsigned first launch is documented where people look.** `docs/APPS.md` and the landing page
  both give the one-liner that authorises the app —
  `xattr -dr com.apple.quarantine /Applications/Hermey.app` — next to the right-click → Open route,
  because "cannot be opened because the developer cannot be verified" is the first thing a Mac user
  meets and the fix is not obvious.

## [0.1.143] — 2026-11-11

### Added
- **The Mac app is published as a `.dmg` as well as a `.zip`.** The image opens as a window with
  `Hermey` beside an `Applications` shortcut, so installing is one drag instead of unzip-then-move. The
  zip stays for scripts and build servers, and both are `hdiutil verify`-checked before upload. No
  notarization is involved: a disk image is not what Gatekeeper objects to — the unsigned app is, and
  it behaves the same inside an image as inside an archive.

## [0.1.137] — 2026-11-10

### Fixed
- **The chat scrolls again on iOS.** A `DragGesture(minimumDistance: 0)` on every message row took each
  touch from the scroll view, so nothing scrolled. The press location it was added for is not worth a
  dead chat: the card's arrow now points at the middle of the message's **visible** slice, measured from
  the row's frame against the screen, and the long press is the only gesture on a row again.

## [0.1.134] — 2026-11-10

### Fixed
- **The long-press card opens where your finger is.** It was anchored to the message's whole
  rectangle: for a long message that rectangle is taller than the screen, so "above the row" meant the
  top of the page. The card now anchors to the press point inside the row, and chooses its side from
  the pressed line rather than from the row's middle.

## [0.1.131] — 2026-11-10

### Fixed
- **The long-press card opens above a message at the bottom of the screen.** It was asked for with a
  fixed `arrowEdge: .top` — always below the row — and at the bottom of the screen there is no room
  below, so iOS placed what fitted and clipped the rest. The reactions are the first thing in the card,
  so they were exactly what disappeared, leaving slivers of colour along the top edge. The row now
  reports its own frame and the card opens on whichever side has room.

## [0.1.128] — 2026-11-10

### Fixed
- **Switching bots no longer flashes an empty chat.** Every switch cleared the pane and then waited
  for `resumeSession` — one round trip, 1–2 s, every time, including going back to a conversation that
  was on screen moments earlier. Nothing was cached. Each bot's transcript is now kept in memory (the
  eight most recent, oldest evicted), the pane paints that snapshot *before* anything is asked of the
  host, and the resume still runs and silently replaces it. A bot with nothing cached says "Opening
  cody…" instead of the "Start the conversation with cody" placeholder, which claimed the history was
  gone. "Reset conversation" evicts the snapshot, so a reset stays reset.

## [0.1.120] — 2026-11-10

### Fixed
- **The emoji picker hangs off the smiley, and 👍 is not ringed.** The popover was attached to the
  message row, so it anchored to the row's whole width — opening below and to the right of the button,
  465 pt wide, arrow pointing at nothing. It is attached to the smiley now
  (`attachmentAnchor: .rect(.bounds)`, `arrowEdge: .bottom`) and sized to its six emoji. The square
  outline around the first emoji was macOS handing focus to the popover's first control: focus is off
  and the focus effect disabled, and each emoji has a name for its tooltip.

### Added
- **Tooltips on the desktop's buttons.** Glyph buttons had no answer on hover while every one of them
  already carried a `label` for VoiceOver and the message row already passed a `help:` that was never
  used. `HermeyIconButton` now shows its label as the tooltip (macOS only — iOS has no hover), the
  message action glyphs show theirs, and the composer's dismiss/cancel-reply/remove-attachment ✕, the
  jump-to-latest button and read-aloud are all named. Menu items and alert buttons are left alone:
  macOS does not draw tooltips inside menus.

## [0.1.115] — 2026-11-10

### Fixed
- **Double-clicking the top strip zooms the window everywhere, not just over the chat.** The stand-in
  title bar started 96 pt in — past the traffic lights — which left the band above the sidebar's
  search field dead: the same gesture that zoomed the window over the conversation did nothing there.
  It now covers the full width (the traffic lights are hit-tested by the window's own frame first),
  and a double-click follows the system preference (Desktop & Dock → "Double-click a window's title
  bar to": zoom, minimise, or nothing) instead of always zooming.

## [0.1.112] — 2026-11-10

### Fixed
- **The shared computer takes a physical keyboard.** Keys were only read from the viewer's hidden text
  area, and on a Mac nothing ever focused it — no soft keyboard, the ⌨ button hidden for coarse
  pointers, the pane opening with the caret nowhere — so typing went into the void while the remote
  desktop sat there looking ready. The page now reads keys at the document (one capture-phase
  listener, covering the text area, the canvas and the body), focuses the text area on a pointer press
  on desktops so paste and dictation still have a target, and leaves ⌘ chords to the Mac.

- **Reactions are on the message, not behind a menu.** The desktop's action row (speak, copy, reply)
  gained a smiley that opens the six basic reactions; the phone's long press now raises one compact
  card — the six emoji on top, four 32 pt rows under them — instead of a system menu taller than the
  message with the emoji hidden behind "Add reaction".

## [0.1.109] — 2026-11-10

### Added
- **The phone can copy a code block — and both apps say when they did.** The desktop's code cards had a
  copy button that copied in silence, so the same press happened twice; the phone's had no button at
  all, leaving a long press and two drag handles as the only way to take a command off the screen. One
  shared `CodeCopyButton` now sits in both headers — language on the left, verb on the right — and the
  glyph turns into a tick where it stands for a second and a half, with a haptic, before going back.

## [0.1.106] — 2026-11-10

### Added
- **Mark all as read.** The ⋯ menu on both apps — the bot list's and the conversation's — now clears
  every badge at once. Opening a chat has always read it; this is the same act for the list, so nine
  badged bots and a couple of badged rooms no longer have to be opened one by one to clear dots the
  person never meant to read. The marks are written the same way opening a chat writes them, so a dot
  cannot return on the next refresh, and each room is read up to its own `latest_seq` rather than a
  number this side invents. The item greys out when nothing is waiting.

- **The app says what is on screen at launch.** A blank rounded panel appeared over the sidebar on a
  first launch and closed with Esc, and no surface in the app presents itself: every overlay is behind
  a flag the user raises. Rather than guess, the workspace now writes two lines to the log a second
  after launch — every window with its class, title, identifier, visibility, level, size and origin,
  and the state of every flag that can raise a surface — readable in Settings → View log. A palette
  with no verbs is also refused now instead of drawing an empty box.

### Changed
- **The Mac's ⋯ menu no longer offers "Bot computer…"**: the header's own display button is the door,
  and a verb that repeats the button beside it made the menu read as a second toolbar.

## [0.1.100] — 2026-11-10

### Added
- **A picture you sent has no Save.** The viewer takes `canExport`: off for your own attachment (it is
  already on your disk — saving it back is busywork), on for a picture the host produced or one that
  arrived from elsewhere. Copy stays either way.

- **The footer fits a phone.** The bar was four text controls plus a primary button, so on a narrow
  screen `Done` was squeezed to `D…`; the secondary verbs are glyphs with 30 pt targets now, the
  report ("Copied", "Saved") is a word over the picture instead of a fifth control, and `Done` has
  `fixedSize` and the highest layout priority.

## [0.1.97] — 2026-11-10

### Added
- **Pictures open.** Clicking an attached image on the Mac, or tapping one on the phone, now opens a
  viewer instead of doing nothing: the picture at its own size with zoom (+/−, `Fit`, pinch), the
  pixel dimensions and file size, Copy, and — for pictures you did not send — Save (Mac: a save panel;
  phone: the share sheet). The
  bytes are shown exactly as they arrived — nothing is re-encoded. `ImageViewer` lives in
  `HermeyUI`, so the artifacts a host generates will open in the same one once they are rendered in
  a transcript (they are not drawn anywhere yet — the host sends no attachment metadata for its own
  replies, so that needs a host-side fetch, not a view).

## [0.1.93] — 2026-11-10

### Changed
- **Text is no longer washed out on the Mac.** `TypeScale.font` accepted a `Font.Weight` and dropped
  it: `.custom("Inter", size:)` cannot take one, so all 64 call sites that asked for `.semibold` or
  `.medium` drew the regular face — and Inter is not bundled, so the request fell back to the regular
  system face as well. The helper now asks for Inter only when the family is actually installed and
  otherwise draws the system face *at the weight requested*, at sizes rounded to a half point (a 0.85
  step used to draw 11.9 pt). The Mac composer's text view follows the same rule instead of asking
  `NSFont(name:)` for a family name, which always answered nil.

## [0.1.90] — 2026-11-10

### Changed
- **Opening the shared computer no longer clips the window.** The computer pane was a fixed 520 pt
  added to a window whose minimum width was computed for two panes, so the `HStack` overflowed and the
  shell was cut on *both* sides — the bot panel's labels on the left, the pane's buttons on the right.
  The pane now has a floor (320), an ideal (520) and a ceiling (760), the conversation hands back some
  width while it shares the window, the window's minimum follows the arrangement
  (`WindowLayout.minimumWidth`), and a narrow window is grown to fit rather than clipped.

## [0.1.87] — 2026-11-10

### Changed
- **The Mac stays paired across launches.** The pairing was written only to a data-protection
  Keychain item, which needs an application identifier — and the app ships unsigned, so
  `SecItemAdd` answered `errSecMissingEntitlement` (-34018), nothing was stored, and every relaunch
  asked for a fresh code from `hermey pair`. `PairingStore` now writes all three tiers it can
  (data-protection Keychain, login Keychain, and a `0600` file excluded from backups under
  Application Support) and reads the Keychain first, the file second; Settings says which one holds
  it, and the pairing log records the `OSStatus` when a tier refuses.

## [0.1.84] — 2026-11-10

### Changed
- **A pairing code is now accepted by the host instead of answered 422.** The Mac app sent the claim
  body as `publicKey`/`deviceName`; the host's model is `public_key`/`device_name`, so the request
  failed validation ("field required") and the sheet could only report the status code. The body and
  its field names moved to `PairClaimBody` in the kit (the phone had always spelled them itself), and
  refusals now carry the host's own reason — including FastAPI's array-shaped `detail`.

## [0.1.80] — 2026-11-10

### Changed
- **A code from `hermey pair` pairs on a Mac that has never paired.** A fresh Mac has no remembered
  host, so a bare eight-digit code parsed to nothing and the sheet called it "not a pairing code" —
  the digits were refused on the device and never reached the host; only the full `hermes://` link
  worked. `PairingLink.classify` now separates *a code with no address* from *not a code*, and the
  sheet answers the first by keeping the digits, opening Advanced and focusing the address field
  (which it then claims against). An address typed there also outranks one remembered from the last
  pairing, so re-pairing to a different host no longer needs the link.

## [0.1.75] — 2026-11-10

### Added
- **"N unread" in a bot chat's header strip:** the replies waiting in the *other* chats (other bots
  plus any group chat with new lines), refreshed while the chat is open. It sits beside the model
  chip and takes the entries count's place while it is showing — one count per row — and tapping it
  goes back to the list. It is **not** on the back button: a custom bar button is drawn by iOS inside
  its own glass capsule, which pushed the title off centre, and hiding the system back button
  disabled the edge-swipe, so that version could not ship.

### Changed
- **The three-dot menus open smaller.** The bar button is unchanged (a bare glyph, as before) — the
  popup was what was wrong: every row's label is shorter ("Search", "Compact", "Reset chat",
  "New group chat", "Hidden bots"), so the panel is narrower without losing a single verb.

- **The edge-swipe stopped going back.** Hiding the system back button to draw one that carried the
  unread bubble also switches off `interactivePopGestureRecognizer`, and the delegate it was handed
  back did not survive SwiftUI's layout passes. The bar keeps its system back button, so the swipe,
  the centred title and the bar's own chrome are the ones iOS draws.

## [0.1.66] — 2026-11-10

### Added
- **Unread badges on group chats.** A room row now carries the number of bot messages that landed
  since this device last read it, drawn on the room's faces exactly where a bot's count sits on its
  portrait. `groups.list` reports only each room's newest `seq`, so the count comes from the room's
  own log — fetched only for rooms that moved, and seeded rather than badged on first sight.

- **Settings → Diagnostics → View log** (About → *View log…* on the Mac): a timestamped, on-device
  record of what the app did — connects, socket drops and reconnects, failed session opens, refused
  sends, compaction failures, room reads — with Copy, Share and Clear. The log survives a relaunch,
  is capped at 400 lines, and mirrors to the system log for `log stream` on the Mac.

### Changed
- **A conversation has one gutter.** `Geometry.chatGutter` (16 pt on the phone, the Mac's 24 pt
  reading inset) is used by the transcript *and* the composer, in both a bot chat and a group chat.
  A room's composer used to sit flush against the screen edges while its bubbles stopped 12 pt in,
  and a bot's composer was 4 pt wider than its own text; both now line up.

## [0.1.63] — 2026-11-10

### Changed
- **A reply printed itself twice while it streamed.** The host streams the whole message of the turn
  while each paragraph it seals (at a tool call, again as `message.interim`) becomes a row of its
  own, and the rules only compared against the *last* row — so a turn whose two earlier paragraphs
  were already on screen got them printed again in the bubble underneath (screenshot, 03:16: "Two
  answers change the plan…" and "Chrome 157 is in…" twice). The bubble and the completion gate now
  compare against every row the turn has written and keep only the paragraphs nobody has said.

- **"could not compact: session.compress timed out after 120s".** A compaction is a real model turn
  on the host, budgeted there to 600 s (`compression.context_total_ceiling_seconds`); the app cut it
  off at 120 s, so a large bot (218k tokens) could never compact from the phone. The client ceiling
  is now 660 s, the host's own budget plus a margin.

## [0.1.58] — 2026-11-10

### Changed
- **A long bot conversation would not open at all on the phone.** `session.resume` answers with the
  whole transcript in one frame; this bot's chat is 3.4 MB, and iOS refuses to deliver a message
  that size — "could not open the conversation: … Message too long" — so the screen stayed empty
  while the socket reconnected to retry the same oversized frame. The bridge now ships the newest
  page with the resume (200 rows / 512 KB, whichever comes first) and serves older pages from its
  own copy of that resume, which the transcript reaches through a new **Load earlier messages** row
  on the phone and the Mac. Measured through the live bridge: 3,396,481-byte resume became 423,243
  bytes, and paging walked all 1,450 rows back to the start with no gap.

## [0.1.52] — 2026-11-10

### Changed
- **Bot computer clicked in the wrong place while zoomed, taps stopped registering, and the last
  reply duplicated itself row-by-row.** noVNC counted the zoom twice in every pointer coordinate
  (patched, with a check under `Tools/verify`); its touch recogniser was being fed a partial event
  stream and wedged, so this page now owns touch input outright; and the same paragraph arriving as
  a sealed commentary, an `message.interim` and a completion is now written once.

## [0.1.49] — 2026-11-10

### Changed
- **Right click landed away from the pointer, and pinching stopped working once its menu was open.**
  The click now goes where the pointer stands, not between the fingers; and noVNC's capture proxy
  div — laid over the whole page by its legacy `setCapture()` on a synthetic press — is released
  afterwards instead of swallowing every later touch.

- **The last reply appeared twice while it streamed.** A commentary sealed as `message.interim`
  became both a row and the live bubble; the bubble now prints only what the trailing row has not
  already said, and a completion that repeats that row does not append a second copy.

## [0.1.46] — 2026-11-10

### Added
- **Bot computer: right click.** A two-finger tap while in control is a right click at the point
  between the fingers (`MouseEvent.buttons: 2` through noVNC's own pointer path), with a one-time
  hint on take-over.

## [0.1.43] — 2026-11-10

### Changed
- **Bot computer: pinching froze the pointer, and there were two keyboard buttons.** The pinch
  swallowed the `touchend` noVNC needed to close the gesture it had opened, leaving a button pressed
  for the rest of the session; it now releases the pointer explicitly and lets the touchend through.
  The header keyboard button is gone — the floating ⌨ in the picture (touch devices only) is the one
  that works, because a tap in the page is the only focus WebKit accepts as a user gesture.

## [0.1.40] — 2026-11-10

### Changed
- **Typing, zooming and empty timestamps.** The Bot Computer keyboard did nothing (iOS raises keys
  only for an editable focused by a tap inside the page, so there is now a hidden text area, a real
  ⌨ button, and keys sent through noVNC's `sendKey`); there was no way to zoom (pinch 1×–4× and
  two-finger pan, with one finger still the remote pointer); and hiding tool calls left wordless
  assistant banner rows as blank bubbles with a timestamp — those rows are gone, and times now show
  only on messages with something to read.

## [0.1.37] — 2026-11-09

### Changed
- **Bot computer showed `NSURLErrorDomain Code=-999 "cancelled"` on opening.** That is a cancelled
  request, not a fault: the poll loop restarts on every state change and SwiftUI cancels the request
  in flight. Cancellations are now silent, other failures are one sentence instead of an NSError
  dump, and a healthy poll clears a stale strip.

## [0.1.34] — 2026-11-09

### Changed
- **Bot computer showed nothing at all.** The view loaded the `wss://` socket as if it were a web
  page, so the bundled viewer never ran — no script, no socket, no picture, and a spinner where the
  desktop should be. It now loads `hermey-novnc://local/botcomputer.html?ws=…` with the socket as a
  query parameter (one builder in HermesKit, tested), which is what the bridge log showed was missing:
  tickets minted, viewer socket never opened.

## [0.1.31] — 2026-11-09

### Changed
- **Bot computer: the window, the input and the black pane.** Three defects from the first hands-on
  test. The phone showed it in a sheet, so dragging the desktop dismissed it — it is now a full page
  with its own Close button. "Take over" enabled nothing: the flag was pushed into the page before
  noVNC's module had loaded and was never replayed, so pointer and keyboard stayed off; the page now
  keeps the flag and applies it on connect, and a keyboard button raises the keys on purpose. Taking
  over or handing back left a black pane: the viewer is now re-opened on a fresh ticket after every
  lease change, says "Connecting…" until the socket is up, retries a dropped stream twice, and shows
  the page's own error text instead of a silent black rectangle.

## [0.1.28] — 2026-11-09

### Changed
- **"Show tool calls" off now hides the cards.** The switch was wired to the card's *output*, so a
  user who turned tool calls off still saw every command in the chat and read the setting as broken.
  Off removes the tool rows from the transcript (history is untouched — turning it back on shows them
  again) and stops the running turn from drawing live cards either. The label now says what it does.

## [0.1.22] — 2026-11-09

### Added
- **Bot computer** in both apps: the host's shared headless desktop, opened from a bot's chat — the
  phone's ⋯ menu, or the Mac's display button / ⋯ menu. The Mac shows it as a **right-hand panel**
  with a full-screen option; the phone opens a full-height sheet. Watching is live; **Take over**
  enables input (the host's lease is the gate), **Hand back** returns the screen to the bots.

- The bridge's `/v1/display` surface: status, thumbnail, start/stop, the takeover lease, and a
  single-use ticket for the RFB socket (the gateway's own ticket never reaches a device).

- noVNC 1.7.0 is bundled in both apps (unmodified, MPL-2.0) and served to the viewer over a private
  URL scheme, so its ES-module imports resolve without a file:// origin problem.

### Notes
- The desktop is **shared by every bot**: the same browser profile and the same logins, one Xvnc.
  While a human holds control, every bot's `computer_use` is refused — that is the design, not a bug.

- iOS keyboard input into a remote desktop is the weakest spot; typing a password or a 2FA code is
  the supported case, not general typing.

## [0.1.14] — 2026-11-09

### Added
- The Mac **Pair a host** sheet takes a code: paste the eight digits from `hermey pair`, or the whole
  `hermes://pair?…` link, and the app claims its own device row (`PairingClaim`, `PairingLink`).
  One field up front; the WebSocket URL / device ID / token fields live behind **Advanced**.

### Fixed
- A code from `hermey pair` could not be used on the Mac at all — the sheet had no claim step, so a
  pasted code went into the URL field and the host answered "bad response from the server".
- `Tools/release/sync_store.py` uploads `icon-512.png` when a release lacks it, retries URL checks
  through the CDN's propagation window instead of calling a good URL broken, and names which field
  drifted rather than reporting matching versions as drift.

## [0.1.13] — 2026-11-09

### Added
- Unread counts: each bot's avatar carries a capsule in its bottom-right corner with the number of
  turns that bot wrote after this device last looked at it (`UnreadBadge`, both apps). The breathing
  beacon stays at the end of the row — one says something is waiting, the other says how much.
- `POST /v1/bots/previews` takes this device's read marks and returns the rows plus counts in the one
  read the list already makes. Only the bot's own turns count, only in the session the app opens, and
  a bot with no mark is never counted.

### Fixed
- The AltStore/SideStore source is regenerated from each release's own `.ipa` by
  `Tools/release/sync_store.py` (release asset and `gh-pages`), so a hand-cut release cannot leave a
  stale source behind. It found the source pointing at an `app-icon-1024.png` that was never uploaded.
- The Pages landing page links to the latest release instead of naming one build.

### Added
- `Tools/release/sync_store.py` (+ the `Store sync` workflow): regenerates the AltStore/SideStore
  source from the newest release's `.ipa`, repairs a stale one on the release asset and on `gh-pages`,
  and fails when either still reports a different build. Verified URLs are part of the check — the
  previous source pointed its header at an `app-icon-1024.png` that was never uploaded.

## [0.1.4] — 2026-11-08

### Added
- `setup/install.sh`: one command installs a Hermey host — service user, venv, loopback bridge,
  `tailscale serve` for TLS, `hermey` CLI (status, pair, logs, doctor, update, uninstall), and an
  idempotent upgrade path. It reuses the Hermes dashboard already running on the host.
- `hermey pair` mints a fresh code, a `hermes://pair` deep link and a scannable QR.

### Fixed
- Group chat messages render as markdown (bold, lists, quotes, code, tables) at full width instead of
  raw source inside a narrow bubble.
- Scrolling a group chat dismisses the keyboard, as a one-to-one conversation does.
- A pairing code names the host the requesting client used instead of a fixed domain.

## 0.1.3 and earlier

Bot list home screen, endless conversations per bot, group chats with rename/delete from the row's
context menu, per-message read-aloud through the host voice, copy, reply and reactions, the composer
clear button, approvals, attachments, and the three-pane macOS shell.
