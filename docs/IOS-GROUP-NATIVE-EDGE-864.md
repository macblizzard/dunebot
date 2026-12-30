# iOS group chat native scroll edge — debug 864

Build 863 was visually approved on the physical iPhone for bot chats. In group rooms, the native navigation bar ended in a visible seam and the roster used a separate masked material.

Build 864 changes group-room presentation only. On iOS 26+, the actual vertical SwiftUI ScrollView owns a safeAreaBar with the title, back/close button, menu, horizontal member roster, and optional search/rename/read-only controls. It explicitly uses the native soft top scroll-edge effect, hides the redundant system navigation bar, and removes the legacy material overlay from this code path. Earlier iOS and macOS keep existing chrome. Bot chat source, host service and message transport are unchanged. No snapshot capture, private API or secondary rendering pipeline.

The existing navigation destination retains its full-width swipe-back bridge and editor exclusions. The ScrollViewReader and message IDs, pagination, follow policy, group session, and attachment composer remain in place.

Device acceptance: compare the same group and bot chat while slowly scrolling colored bubbles and text behind the title and roster; the top must blur progressively into sharp text without a seam. Verify fast scroll/deceleration, first and last rows, history prepend, roster horizontal scrolling, back button and full-width swipe (not inside composer/selectable editors), search/rename, menu, sending and attachments, light/dark and Reduce Transparency. Native render evidence and performance are pending physical-device testing. Do not merge or release until approved.
