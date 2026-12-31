# Dunebot iOS — unread back pill and full tool-call details (debug 0.1.868)

**Date:** 31 December 2026 · branch `ios/tool-details-unread-868` from main `2e0e4d68` (after 0.1.866; separate from the 867 attachment-menu fix).

## 1. Unread count in the back button
- `UnreadBackBadge` (DuneKit) formats the visible number: `0` → no number (plain chevron), `1…99` exact, `>99` → `99+`; VoiceOver always gets the exact count. **Semantics:** `unreadElsewhere(excludingBot:)` sums the host-reported unread counts for other bot chats plus `roomUnreadCounts` for rooms, i.e. unread **messages** (not chats), so the accessibility label says "N unread messages".
- `ConversationScreen` back control is one glass `Capsule()` containing the chevron and, when positive, the monospaced-digit number; minimum 44 pt hit target, same dismiss/haptic action. The separate green unread `StatusChip` is removed; the second row is now present only while compacting (no empty row/gap).
- `headerLayoutKey` no longer includes `unreadElsewhere > 0` (the count changes the capsule label, not header height); Dynamic Type/search/compacting remain in the key. No transcript inset or scroll behavior changed.

## 2. Full tool-call details modal
- `ToolDetailsContent` (DuneUI) builds details once per payload revision from `TranscriptEntry.tool` (`ToolDetail`): full `args` invocation (never fabricated from the truncated `context`/row summary), readable output (JSON-unwrapped body) **plus raw result JSON** when it differs (exit code, error and truncation fields stay available), status (running/completed/failed/cancelled), exit code, notes and a duration parsed from the row projection when present. Missing invocation/output have explicit placeholders; no data is invented.
- `ChatToolCard` primary card tap now always opens details (including running/failed/output-empty entries). The inline capped output preview is retained behind its own labelled **Preview / Hide preview** button; it is no longer the primary tap. Group header "Ran N commands" still expands/collapses; each member card opens details and previews separately.
- `ToolDetailsSheet` is a screen-owned `.sheet(item:)` presenting a `NavigationStack` with Done, Copy invocation / Copy output (enabled only when data exists), selectable monospaced text, and scrollable full content (no arbitrary UI truncation). Selection uses `ToolDetailsSelection.Identity` = host origin + bot + session + entry id + live call id; it resolves the exact entry from the open transcript/live rows on each model update, keeps the last-known snapshot labelled when the call is no longer present, clears on bot/session/host change, and never mutates `ChatExpansionStore` or scroll state. Opening/closing does not change row height, expansion state, search result or follow mode.

## Files changed
`Sources/DuneKit/UnreadBackBadge.swift` (new), `Sources/DuneUI/ToolDetailsContent.swift` (new), `Apps/DuneMobile/Views/ToolDetailsSheet.swift` (new), `Apps/DuneMobile/Views/ConversationScreen.swift`, `Apps/DuneMobile/Chat/ChatRowView.swift`, `Tests/DuneKitTests/UnreadBackBadgeTests.swift` (new), `Tests/DuneUITests/ToolDetailsContentTests.swift` (new), `Tests/test_unread_back_tool_details.py` (new), `Tests/test_midnight_shell.py`, `Tests/test_iphone_chat_reimplementation.py`, `CHANGELOG.md`.

## Validation and remaining limits
- Local: targeted Python guards/focus/midnight/tool-run/completion suites pass; Swift parse gate passed; CI build appended below.
- **Physical-device acceptance is NOT RUN**: the numbered back pill at 0/1/9/10/99/100+ on narrow width and Dynamic Type, the details modal for standalone/grouped same-named calls and live running→completed updates, copy/selectable text, VoiceOver, sheet dismissal, scroll anchor/follow preservation, and blur continuity need owner device testing. Host/macOS changes: none. No merge/publish without approval.

## Build 868 artifact (CI verified)
- Workflow run `52847948962` on head `25054958b8fad9c457201605f03d720a49336487`: all jobs success (Python, Rust, Swift packages including `UnreadBackBadgeTests` and `ToolDetailsContentTests`, hygiene/scans, Apps iOS build/archive/IPA validation).
- Artifact `Dunebot-debug-ipa` id `18281304198`; IPA `Dunebot-debug-2505495.ipa`, 20,752,462 bytes; SHA-256 `5eaab84e69e073bd706ef5e8b4b1da9137cfda6808ea6cf69755d0e41f638541`. App + `Dunebot.appex` + `DunebotShare.appex` all **0.1.868 (868)** min iOS 17.0.
- **Not merged or published**; branch `ios/tool-details-unread-868`. Physical-device acceptance remains NOT RUN (see checklist above).

## Owner acceptance
Owner tested the 0.1.868 Debug build on device (together with the 0.1.867 menu fixes) and confirmed both behaviours before approving merge into 0.1.869.
