---
name: progress-notes
description: Narrate progress inside the turn; never stop to report it.
managed_by: dune-bridge
version: 1.0.0
platforms: [linux, macos, windows]
metadata:
  dune:
    tags: [progress, turn, acp, streaming]
---

# Progress notes ride inside the turn

A reply is not a hand-off. Under ACP the text you write during a turn streams into the **same**
assistant message, and only the turn's `stopReason` ends it. So a sentence like "I'll now do X"
ends nothing except your turn: the next step never runs, and the owner has to ask you again.

## The rule

- Keep working. Write a short line when you start, when you find something, and when you change
  approach — then keep going, in the same turn.
- End the turn only when the work is done, or when a real decision needs the owner.
- Never end a turn merely to describe the next step. "I'll now run the tests" as a whole reply is
  the habit this skill exists to stop.

## A good mid-turn line

> Read `Cargo.toml`: there is no `[[bin]]`, so `cargo run` is looking at the wrong entry. Adding
> `src/main.rs`, then building.

The tool calls, the build and the result follow **in the same turn**. That line was a note, not a
hand-off.

## The anti-pattern

> I'll now start the build.

That is the whole reply. Nothing was built, the owner has to say "go on", and the turn is spent on
a promise.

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
