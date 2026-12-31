# Dunebot iOS 0.1.869 (869) release record

**Date:** 31 December 2026 · head `a43ca1aff2d1a7b9af10b499284c3484e41c5b7e` on `main`.

## Merged work
- `fix/attach-menu-867` — bot `+` card outside/focus/draft dismissal; group attach menu anchored to the `+` control instead of a centered dialog.
- `ios/tool-details-unread-868` — unread count in one glass back capsule (exact VoiceOver count, `99+` visual cap), full tool-call details modal, separate inline Preview control, stable scoped identity, honest missing-data states.

## CI / artifact
- Workflow run `52888203780` on head `a43ca1af…`: all jobs success (Python guard suite, Rust `duned`, Swift packages, Apps iOS simulator build/archive/IPA validation, hygiene/scans). macOS steps skipped by `ios_only=true`.
- Packaged plists verified: parent `dev.dunebot.app.mobile` **0.1.869 (869)**; `Dunebot.appex` **0.1.869 (869)**; `DunebotShare.appex` **0.1.869 (869)**; min iOS 17.0.
- IPA `Dunebot-debug-a43ca1a.ipa`, 20,786,396 bytes; SHA-256 `c874f7104bf4a12d12207c63db90bbb2702bb23d63492211d6e4252031451a12`; unsigned Debug.
- Published as `v0.1.869` with asset `Dunebot-0.1.869-b869.ipa`, `altstore.json` on the release and gh-pages; app feed verified at 0.1.869. macOS feed remains 0.1.848; published host remains `duned 0.11.72`. Site/docs/README show 0.1.869.
- Owner confirmed the 867 attachment-menu fixes and the 868 unread back pill / tool-details modal on device before approving merge and publication.
