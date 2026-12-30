# iOS native chat scroll edge — debug 863

User device evidence: the 862 native soft-edge fixture was smooth and visually successful. The 862 snapshot variable-radius path blurred text but was laggy; the earlier opacity-only and rectangular material experiments did not meet the desired effect.

## Implementation

- Use an upright reusable fixed-height UITableView, with the existing SwiftUI interactive chat header hosted as a real child view controller; the header container is registered with the actual scroll view using UIScrollEdgeElementContainerInteraction and the public soft top-edge effect on iOS 26+.
- Remove frame capture, Core Image, display link, diagnostic selector and extra fixture. Retain the earlier-OS fallback only. No group chat, host or macOS source changes.
- Keep the prior newest-first anchor and follow algorithms by reflecting the native coordinates. Short chats stay bottom aligned; older history, tool disclosure and Find retain stable physical positions. Reconcile committed row heights with premeasurement, and retain clipping protection. Header measurement is cached by geometry and layout state, not performed for every scroll frame.

## Pending physical iPhone validation

The production UIKit integration uses the same system scroll-edge family as the successful fixture, but the production rendering and scroll performance are not yet device-proven. Check: sharp text versus progressive blur under the real header, color retention, scrolling and deceleration, no seams/overlap, latest-first launch, short chats, history prepend, streaming/follower, tool expansion/collapse, search focus/navigation, composer keyboard, swipe-back, drawer, unread chip, Dynamic Type, Reduce Transparency, and light/dark modes. Compare with 862 native fixture; do not merge or release until approved.
