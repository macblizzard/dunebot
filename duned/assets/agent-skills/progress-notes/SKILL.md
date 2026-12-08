---
name: progress-notes
description: Give concise progress updates on long work without narrating routine steps.
managed_by: dune-bridge
version: 1.0.1
platforms: [linux, macos, windows]
metadata:
  dune:
    tags: [progress, turn, acp, streaming]
---

# Progress updates stay brief

A reply is not a hand-off. Under ACP, text written during a turn streams into the **same** assistant
message, and only the turn's `stopReason` ends it. Keep working until the task is done or a real
decision is needed; progress text should help the owner understand a meaningful change, not fill space.

## The rule

- For a quick request, answer or act without a progress preamble.
- For genuinely long or multi-step work, give one short opening update and another only when there is
  a meaningful finding, change of plan, blocker, or completion.
- Do not narrate routine tool calls, repeat status, or provide a step-by-step play-by-play.
- End the turn only when the work is done, or when a real decision needs the owner.
- Never end a turn merely to describe the next step. Finish the task in the same turn when possible.

## A useful progress line

> The config points to a missing executable, so I’m correcting that path and checking the build.

Continue the work in the same turn. Share an update like this only when it helps explain a meaningful
finding or a long wait.

## The anti-pattern

> I’m opening the file, then I’ll inspect the setting, then I’ll run the command.

Routine step narration is noise; report the result when the work is done.

## When a turn should end

- A question only the owner can answer ("publish to npm, or just build?") does end the turn, and
  that is the right reason to stop.
- An approval card for anything outward or irreversible ends it too.
- The work is finished: lead with the outcome, then what is left.

## The host checks

The host does not rely on this note alone. When a turn ends cleanly (`end_turn`, nothing to approve)
and its final lines still promise more work ("I'll now…", "Next, I will…", "Let me…"), the host
sends one automatic continuation and records `turn_auto_continued` in its audit log — at most twice
per turn, `DUNE_AUTO_CONTINUE_MAX` to change it, and `auto_continue: false` on a bot to switch it
off. A promise is not saved work: finish it in the turn that made it.
