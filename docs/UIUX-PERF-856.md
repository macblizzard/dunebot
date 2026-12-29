# Dunebot iOS 0.1.856 — scroll responsiveness fix

**Report:** owner reported build 0.1.855 laggy, especially while scrolling on an iPhone (iOS 27.2.1, direct host).

## Source-confirmed causes fixed

1. **Transcript scroll waited on the swipe recognizer.** `PopGestureEnabler.claimScrollPans()` called `require(toFail: swipe)` on every vertical scroll pan. Until the custom recognizer moved ~14 pt vertically and failed, UIScrollView would not start: a sticky first drag on every scroll. The claim is removed; simultaneous recognition keeps horizontal swipe-back alive while the custom recognizer still fails immediately on vertical/leftward motion and still refuses protected composer starts.
2. **4 Hz full-hierarchy walk during scrolling.** The poll ran every 0.25 s and walked the SwiftUI view tree to claim pans, including while the person was scrolling. Poll is now 1.0 s and only re-arms the navigation delegate; the hierarchy walk is removed.
3. **Duplicate touch hit-testing.** Both `gestureRecognizer(_:shouldReceive:)` and the custom `touchesBegan` ran `host.hitTest` + region conversion for every touch (plus the edge recognizer). `shouldReceive` now only checks protected regions for the edge recognizer; the full-screen recognizer decides once in `touchesBegan`, with the composer's live region carrying editor/controls/handle margin.
4. **Preview work on body updates.** `MarkdownPreviewText` looked up/reconstructed an `AttributedString` on every row body update, and plain previews still rendered through `Text(AttributedString)`. Plain text (no inline Markdown markers) now renders as `Text(String)` directly, and styled previews live in `@State`, recomputed only when the raw preview changes.

## Verification & limits

- Python guard suite and Swift parse gate updated; new deterministic source guards in `Tests/test_perf_856.py`; spacing tests for the gesture contract updated.
- No physical iPhone profile/scroll recording was possible from this host. CI iOS Debug build 856 compiles/tests the exact commit; device feel and any remaining scroll cost are owner-verified.
- Composer gesture isolation, full-screen swipe back, edge swipe and room navigation are preserved.
