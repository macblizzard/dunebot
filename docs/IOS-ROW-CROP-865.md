# iOS transcript row cropping fix — debug 865

**Date:** 30 December 2026 · branch `codex/fix-row-safe-area-865` from `codex/group-native-edge-864` (`86eaf1a5`).

## Reported issue
Owner screenshots on 864 show frosted header blur working on bot and group chats, but message bubbles sliced flat mid-line: one at the bottom row (blank composer-inset gap below), one at a row boundary above the next message. Clues: `ChatTranscriptCell` began clipping in 863/864 while the upright table row host was created as `UIHostingController(rootView:)` with default `safeAreaRegions`; rows intersecting the status area or home indicator therefore inherit nonzero window safe-area insets into SwiftUI, shifting/shrinking the premeasured content inside its fixed row height and causing the hard crop. (Existing `ChatTranscriptHost` header host already used `safeAreaRegions = []`; row hosts did not.)

## Fix
In `ChatTranscriptCell.configure` when creating the row hosting controller:
- `controller.safeAreaRegions = []`
- `controller.view.insetsLayoutMarginsFromSafeArea = false`
- `controller.view.preservesSuperviewLayoutMargins = false`
- `controller.view.directionalLayoutMargins = .zero`

No row height, transcript geometry, edge effect, attachment or host logic changed. Added `Tests/test_row_crop_865.py` source guard and CHANGELOG 0.1.865. Swift parse gate passed locally; CI build 0.1.865 requested.

## Evidence status
Build/CI and packaged plist verified; **physical-device visual verification pending owner test**. If any bubble still clips after 865, next check is actual row height vs rendered height (measurement/render width or markdown block parity), not the backdrop.

## Build 865 artifact (CI verified)
- Run `52703794132` on head `760ef2f77630026ae43b1de805b53cf47baa80c1`: all jobs success (Python, Rust, Swift packages, Apps, hygiene/scans).
- Artifact `Dunebot-debug-ipa` id `18223161550`; IPA `Dunebot-debug-760ef2f.ipa`, 20,586,962 bytes; app + both extensions **0.1.865 (865)** min iOS 17.0.
- SHA-256 `234b98b1fce95c7e36575b76fcae3a25f7c975c0e7a6c3ad1126948838a29ae2` (unsigned Debug).
