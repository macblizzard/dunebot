# iOS debug build 862 — blur experiment

Device evidence from 861: both unmasked material probes made a rectangular tinted/frosted panel; both native edge probes left text sharp; both tapered probes diminished contrast but did not progressively defocus text. The fixed-height chat also showed overlapping rows in several modes.

862 adds two experiments (no release behavior change):

* **Variable radius** in the existing direct bot chat. Only the transcript subtree is sampled, in memory, at up to 30 fps and no more than 2x image scale. Apple's public Core Image masked variable blur uses a grayscale radius map, not an opacity mask; the top is strongly defocused, the bottom approaches a zero-radius copy. No image is persisted or transferred. Fallback is native thin material on capture failure or Reduce Transparency. This is a prototype: verify pixel alignment and frame cost before considering production. The debug menu preserves previous selections from 861; choose Variable radius explicitly.
* **Open native blur test** in the debug menu. A separate upright SwiftUI ScrollView with a real top safeAreaBar and synthetic high-contrast content. Scroll coloured cards and stripes under the header; compare Soft and Off. It does not write to the host or change the real conversation.

Cell reuse containment is separate from optics: clip the actual UIKit cell/content/hosting view and invalidate its layout on replacing the hosted root. Verify the two formerly overlapping messages are fully visible, not merely clipped; if text is missing, investigate height prediction and committed table geometry next.

Acceptance: sharp text loses actual detail toward top, underlying colours remain, no horizontal seam or duplicate sharp letters, no lost line or timestamp, no flicker/stale snapshot, no visible lag while scrolling, keyboard/search/unread chip and resize remain usable. Compare real chat and reference fixture on the same device. Test Reduce Transparency. Do not merge the diagnostic branch until visual and performance results are reviewed.
