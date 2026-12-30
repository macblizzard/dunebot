# Dunebot iOS — progressive frosted-glass chat header (candidate 0.1.859)

**Date:** 30 December 2026  
**Base:** head `6faf9ef5` (verified build 0.1.858) on `uiux/completion-849`; candidate **0.1.859 / build 859**. iOS only; no host, macOS or release changes.

## Root cause (source-confirmed) and path

- **Root cause:** `TranscriptEdgeStandIn` applied the fade gradient as `blurHost.layer.mask = blurMask` on an **ancestor** of the `UIVisualEffectView` instead of the effect view's own mask. Apple's `UIVisualEffectView` contract warns that an ancestor layer mask can invalidate or suppress the effect; the resulting sharp/dimmed glyphs match the owner's report. The native iOS 26 top edge effect was simultaneously hidden on both the table and wrapper, so it could not rescue the material. The old band was also a hardcoded `safeTop + 92` unrelated to measured header chrome, and covered no group roster backdrop.
- **Path used:** Phase B (supported direct UIKit mask of a real live blur). No private filter/KVC, no variable-radius blur claim, no Core Image screenshot pipeline, no SwiftUI `blur()` overlay. The gradient is an alpha taper of a genuinely defocused backdrop; transition may blend sharp/blurred copies (accepted only if device review approves).

## Implemented

- `Sources/DuneUI/ProgressiveHeaderBackdrop.swift` (`iOS`): upright noninteractive `ProgressiveHeaderBackdropView` with `UIVisualEffectView(effect: UIBlurEffect(style: .systemThinMaterial))`, clear alpha-1 ancestors, no clipping/rasterisation/compositing-group isolation; gradient `HeaderFadeMaskView` attached with `effectView.mask = fadeMask` (direct `UIView.mask`), reapplied with implicit actions disabled on size/mode change and when moving to a window. Gradient stops: black 0–0.42 (max softness through status/upper header), 45% at 0.72, clear at 1 (foot).
- Accessibility modes via pure `ChatChromeGeometry.headerBackdropMode(reduceTransparency:increaseContrast:)`:
  - normal → pure live blur (no wash/tint);
  - Increase Contrast alone → real blur + subordinate page-colour veil (0.24→0.10→0);
  - Reduce Transparency → purposeful solid page gradient fallback (effect hidden);
  - observers for `reduceTransparencyStatusDidChangeNotification`, `darkerSystemColorsStatusDidChangeNotification` and trait/theme changes update live; decorative non-accessible (`accessibilityElementsHidden`, `isUserInteractionEnabled = false`).
- `Apps/DuneMobile/Views/TranscriptTable.swift`: `TranscriptEdgeStandIn` is now a thin `ProgressiveHeaderBackdropView` subclass; legacy and active containers use it; no ancestor mask remains. `TranscriptContainerView` uses measured geometry and window safe area fallback.
- `Apps/DuneMobile/Chat/ChatTranscriptController.swift`: `ChatTranscriptHost` takes `headerHeight`; active `ChatTranscriptContainerView` lays the backdrop from y=0 (physical top given `.ignoresSafeArea`) to `ChatChromeGeometry.headerBackdropHeight(safeTop:headerHeight:tail:)` using `max(safeAreaInsets.top, window.safeAreaInsets.top ?? 0)`, clamped to bounds. Backdrop frame change never alters content insets, row heights, anchors or streaming follow logic. Top edge effect stays disabled (no competing effect).
- `Apps/DuneMobile/Views/ConversationScreen.swift`: measures the actual `floatingTop` height through a preference (`HeaderChromeHeightKey`, default 48) and passes it as `headerHeight`, so expanded search/status chips extend the backdrop; `transcriptTopPadding` remains unchanged layout clearance.
- `Sources/DuneUI/GroupChatViews.swift`: iOS group rooms add the same `ProgressiveHeaderBackdrop` behind the floating roster strip (`Geometry.roomHeaderFade + 16` = 52 pt, aligned top of the transcript, below the native navigation bar) as a noninteractive layer between transcript and roster. Native room header/back button untouched; macOS/browser unchanged.
- `Sources/DuneKit/ChatRowLayout.swift`: pure `headerBackdropHeight(safeTop:headerHeight:tail:)` (tail bounded 0–28 pt) and `headerBackdropMode`; unit tests added.

## Files changed

`Sources/DuneKit/ChatRowLayout.swift`, `Sources/DuneUI/ProgressiveHeaderBackdrop.swift` (new), `Sources/DuneUI/GroupChatViews.swift`, `Apps/DuneMobile/Views/TranscriptTable.swift`, `Apps/DuneMobile/Chat/ChatTranscriptController.swift`, `Apps/DuneMobile/Views/ConversationScreen.swift`, `Tests/DuneKitTests/ChatReimplementationTests.swift`, updated prior material guards (`Tests/test_reply_banner_style.py`, `Tests/test_iphone_chat_reimplementation.py`, `Tests/test_uiux_completion_849.py`), new `Tests/test_backdrop_859.py`, `CHANGELOG.md`, this report.

## Verification and what is NOT verified

- Local: Rust suite/guards and Swift parse/CI for this candidate (see build section below).
- **No physical iPhone evidence was captured by this agent.** Mandatory acceptance screenshots (baseline, unmasked diagnostic, final candidate, Reduce Transparency / Increase Contrast, direct + group, light/dark, scrolling recording) and visual acceptance against the owner's comparison are **NOT RUN / AWAITING DEVICE VALIDATION**. Simulator/CI compilation does not prove the physical material. The feature is not to be reported as visually accepted until the owner verifies on device.
- Performance/Instruments comparison, Reduce Motion/Dynamic Type/VoiceOver and rotation matrix, and edge-swipe/selection regression on device are **NOT RUN**. Source preserved 856 scroll optimizations and gesture protection; backdrop is one persistent view per screen, no snapshot/frame pipeline and no per-token rebuild.
- The 16 pt default tail (clamped 12–28 possible) is an initial tuning value; compare screenshots on device and adjust `tail` / material style (`.systemMaterial` vs `.systemThinMaterial`) if the transition or colour retention needs it. This is masked uniform blur, not true variable-radius blur.

## Build 859 artifact (CI verified; device visual gate pending)

- Workflow run `52647924654` on head `f2b2d8eaf3b1413c85ad4f64427982972890ddcd`: **all jobs passed** after rerunning one unrelated Rust timing flake (`harness::update`); Apps iOS simulator build + archive + IPA validation succeeded on attempt 1, artifact retained. Python guards, secret/hygiene, dependency scan, Swift packages build + tests (including new geometry/mode tests) passed.
- Artifact `Dunebot-debug-ipa` id `18199563394`; IPA `Dunebot-debug-f2b2d8e.ipa`, 20,464,881 bytes.
- Packaged plist verification: parent `dev.dunebot.app.mobile` **0.1.859 (859)** min iOS 17.0; `Dunebot.appex` **0.1.859 (859)**; `DunebotShare.appex` **0.1.859 (859)**.
- SHA-256 `06b9178224ef7a54d61a4905c7fbc2340adfc02fcd70aee9a6bfd53dd3862879`; unsigned Debug.
- **Visual/device acceptance remains NOT RUN**: this build proves compilation/guards and the source-level direct-mask fix only. Owner must compare full-screen screenshots/scroll on iPhone (direct + group, light/dark, Reduce Transparency and Increase Contrast independently); adjust `tail` 12–28 pt or material style if needed. No host/macOS/release changes.


## Build 860 correction — direct layer mask

Owner device report on 859: group chat showed live blur, but direct bot chat still showed the old opacity fade without backdrop defocus. Source-level cause: `effectView.mask = fadeMask` (UIView mask on the visual effect view) kept the material's tint opacity but disabled the living blur on device; the direct chat's native top edge is hidden, so nothing supplied real defocus (the group blur came from the native/scroll path).

Correction: the taper is now a `CAGradientLayer` assigned directly to the effect view's own layer (`effectView.layer.mask = fadeMaskLayer`, cleared before reassignment on size/mode change), not `UIView.mask` and never an ancestor layer. `standIn` is explicitly unhidden and brought to front in the transcript container on every layout. Stops and accessibility modes are unchanged. This remains Phase B (masked uniform blur, not variable radius); physical visual acceptance is still required — the 859 IPA was superseded by 0.1.860.

## Build 860 artifact (CI verified; device visual gate pending)

- Workflow run `52661788402` on head `99a049d7445efc180c9dabf60f5b2b3b859f479b`: **all jobs passed** after rerunning one unrelated Rust harness login-test flake; Apps iOS build/archive/IPA validation succeeded and artifact retained. Python guards, Swift packages, hygiene/scans passed.
- Artifact `Dunebot-debug-ipa` id `18206515265`; IPA `Dunebot-debug-99a049d.ipa`, 20,463,917 bytes.
- Packaged plist verification: parent `dev.dunebot.app.mobile` **0.1.860 (860)** min iOS 17.0; `Dunebot.appex` **0.1.860 (860)**; `DunebotShare.appex` **0.1.860 (860)**.
- SHA-256 `280a739d16365e376828c30341bf539f08fa739094bb9c6eaa88832eb37c50b3`; unsigned Debug.
- Contains the direct `effectView.layer.mask = fadeMaskLayer` correction and frontmost stand-in ordering. **Physical visual acceptance is still NOT RUN**: owner should verify direct bot chat now shows live backdrop blur with the soft faded foot, then group chat and both accessibility settings. If direct chat still shows only tint, the next fallback is an unmasked blurred band plus native soft edge or a variable-radius renderer; no release/host/macOS changes.
