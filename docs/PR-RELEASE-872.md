# Consolidated iOS 0.1.872 review

Scope: all nine open PRs at review, #140 through #148. Publish an iOS Release IPA only; retain macOS 0.1.848 and the existing duned 0.11.74 release.

| PR | Decision | Behavior |
|---|---|---|
| #140 | Include with integration hardening | A refused send releases its optimistic running claim; host events received meanwhile prevent stale rollback. |
| #141 | Include with route fencing | Failed corrections preserve subsequent text and recover to the original bot/account. |
| #142 | Include | Queue refresh uses the same operation claim as edit/delete/promote; a stale read cannot restore a deleted queued row. |
| #143 | Include | Editing a removed queue entry merges its words with text typed while removal awaited the host. |
| #144 | Include with integration hardening | Upload/submit failure preserves subsequent text. Attachments and reply targets are consumed only after an accepted send. |
| #145 | Include | Send after preserves both the offered message and newer composer text. |
| #146 | Include with navigation recovery | Cancel and send refuses to consume changed drafts/files and parks recovered words if navigation changed. |
| #147 | Include | Upload snapshots preserve files picked for the next message. Navigation cannot redirect remaining uploads or submission. |
| #148 | Include | A message quotes its captured reply, leaving any later reply selection for the next message. |

All original PR heads are retained as merge parents. Conflicts were in overlapping recovery code and Python source guards; neither side was discarded. The tested 871 Atlas attribution fix and its 870 notification/Live Activity base are carried forward. Native frosted headers and group chat features are unchanged.

## Validation

New `SendRecoveryTests` exercise failed submission, upload failure, newer host events during an awaiting submit, later file/reply/draft selection, navigation during upload, and fallback choices. The queue PR adds a runtime regression for a refresh that overlaps deletion. Existing attribution tests cover ordinary cleanup prose and genuine bot-to-bot labels.

PR #144 previously failed in the unrelated Rust integration test `a_host_configured_the_old_way_still_works_and_the_answer_names_the_source`: `local.token was never written`. Its change is Swift composer recovery. Validation comes from the [device archive and iOS simulator Debug build](https://github.com/macblizzard/dunebot/actions/runs/53185434209) and the [package/host/repository validation run](https://github.com/macblizzard/dunebot/actions/runs/53187479683). The native app source is identical in those runs; only CI configuration differs. The latter bounds optional cache restoration and runs all Rust tests with one libtest worker to reduce concurrent daemon startup pressure. Compiler and test failures remain fatal. The Python guard suite passed 5,300 tests. This workflow compiles the iOS simulator app; it does **not** execute iOS UI automation.

Physical-device notification delivery, long-running background behavior, APNs credentials and visual performance cannot be proven by CI. Existing notification limitations are not claimed resolved by these nine composer/queue PRs. A sideloaded IPA requires signing with the device owner's certificate. Publication must verify the IPA's embedded version/build and update the public AltStore feed while preserving the older macOS feed.
