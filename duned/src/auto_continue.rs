//! The host's turn-continuation guard: a turn that ends on a promise is not finished.
//!
//! The owner's report was blunt — bots "are just stopping mid turn and then not finishing the tasks
//! entirely". Under ACP the model's own text streams into the *same* reply while it works, and only
//! `stopReason` ends the turn; a bot that answers "I'll now start the build" has ended the turn and
//! the build never runs. Teaching it (the default soul, the `progress-notes` skill) is the first
//! half. This module is the second: when a turn ends cleanly and its final lines still promise more
//! work, the host sends one continuation prompt **inside the same turn** — observable in the audit
//! log as `turn_auto_continued`, capped, and never magic.
//!
//! The rules are deliberately conservative, because a wrong continuation spends the owner's tokens:
//!
//! * only `stopReason: end_turn` — a cancelled, errored or truncated turn is never pushed on;
//! * never when the turn asked the owner something (`permission_requests`, or a closing `?`);
//! * never when the reply already claims finished work ("done", "here is…", "all set");
//! * at most [`DEFAULT_MAX`] continuations per turn (`DUNE_AUTO_CONTINUE_MAX`, `0` disables), and a
//!   bot may opt out with `auto_continue: false` in its binding.

use crate::harness::TurnUsage;

/// What the host says when it continues a turn. One sentence, imperative, and it forbids the exact
/// habit that caused the stop — a second "here is what I will do" is not a continuation.
pub const CONTINUE_PROMPT: &str =
    "Continue: finish the task you were doing. Do not report progress as a separate reply.";

/// How many continuations one turn gets by default. Two is enough for the observed failure (stop
/// after discovery, stop after the first edit) without turning a confused model into a loop.
pub const DEFAULT_MAX: u32 = 2;

/// A ceiling on the environment variable: a typo of `100` must not buy 100 model turns on one send.
pub const HARD_MAX: u32 = 4;

/// The promise patterns, lowercase. They are the shapes a bot uses when it narrates the next step
/// *instead of taking it* — the owner named these himself ("I'll now", "Next, I will", "Let me").
const PROMISES: &[&str] = &[
    "i'll now",
    "i will now",
    "i'll go ahead",
    "i will go ahead",
    "next, i will",
    "next i will",
    "next, i'll",
    "next i'll",
    "next step",
    "let me",
    "i am going to",
    "i'm going to",
    "then i'll",
    "then i will",
    "i'll start",
    "i will start",
    "i'll begin",
    "i will begin",
    "now i'll",
    "now i will",
];

/// Wording that *closes* a turn even when a promise appears near it: a completed-work claim, or a
/// request aimed at the owner. Any of these in the tail suppresses the continuation — being slow to
/// continue costs one more "go on", and continuing a finished report (or answering a question the
/// owner has not seen yet) costs trust.
const CLOSED: &[&str] = &[
    "done",
    "finished",
    "completed",
    "complete",
    "all set",
    "here is",
    "here's",
    "the result",
    "results:",
    "your approval",
    "your permission",
    "need your",
    "if you want",
];

/// Continuations allowed for one turn, from `DUNE_AUTO_CONTINUE_MAX` (default [`DEFAULT_MAX`]).
///
/// Read per turn, like the other `DUNE_*` knobs, so an operator can change it without a restart.
pub fn max_per_turn() -> u32 {
    std::env::var("DUNE_AUTO_CONTINUE_MAX")
        .ok()
        .and_then(|raw| raw.trim().parse::<u32>().ok())
        .map(|n| n.min(HARD_MAX))
        .unwrap_or(DEFAULT_MAX)
}

/// May this turn be continued? `Some(reason)` when yes, `None` for every ending that must stand.
///
/// Every "never" in the module docs is an arm here, so the rules have one home and the tests can
/// pin each of them without a live harness.
pub fn should_continue(
    stop_reason: &str,
    permission_requests: u64,
    cancelled: bool,
    bot_allows: bool,
    continuations_used: u32,
    cap: u32,
    reply: &str,
) -> Option<&'static str> {
    if stop_reason != "end_turn" {
        return None;
    }
    // A permission request is a question the owner has to answer; so is a card. An error or a Stop
    // is the owner's own decision. None of them is a bot that forgot to keep going.
    if cancelled || permission_requests > 0 || !bot_allows || continuations_used >= cap {
        return None;
    }
    promise_in_tail(reply)
}

/// The promise a reply ends on, when it ends on one and claims no finished work.
///
/// Only the last three non-empty lines are read: a promise at the top of a long report is usually
/// the plan for work the report then goes on to describe as done.
pub fn promise_in_tail(reply: &str) -> Option<&'static str> {
    let tail = tail_lines(reply, 3);
    if tail.trim().is_empty() {
        return None;
    }
    // A question ends the turn *on purpose* — it is the one ending the owner wants. The last line
    // is what decides: a reply may quote a question and still finish with a promise.
    if last_line(reply).trim_end().ends_with('?') {
        return None;
    }
    let probe = tail.to_lowercase().replace("let me know", "");
    if CLOSED.iter().any(|mark| probe.contains(*mark)) {
        return None;
    }
    PROMISES.iter().copied().find(|mark| probe.contains(*mark))
}

/// The last `count` non-empty lines, joined — the window a promise has to appear in.
fn tail_lines(text: &str, count: usize) -> String {
    let mut picked: Vec<&str> = Vec::with_capacity(count);
    for line in text.lines().rev() {
        if line.trim().is_empty() {
            continue;
        }
        picked.push(line);
        if picked.len() == count {
            break;
        }
    }
    picked.reverse();
    picked.join("\n")
}

fn last_line(text: &str) -> &str {
    text.lines().rev().find(|line| !line.trim().is_empty()).unwrap_or("")
}

/// One turn's spend across its own continuations: the sum, or `None` when nobody measured any of
/// them (`Some(0)` would be a number the owner trusted that no driver sent).
pub fn merge_usage(sum: Option<TurnUsage>, next: Option<TurnUsage>) -> Option<TurnUsage> {
    match (sum, next) {
        (None, None) => None,
        (Some(acc), None) => Some(acc),
        (None, Some(next)) => Some(next),
        (Some(a), Some(b)) => Some(TurnUsage {
            input_tokens: a.input_tokens + b.input_tokens,
            output_tokens: a.output_tokens + b.output_tokens,
            total_tokens: a.total_tokens + b.total_tokens,
            cost_usd: match (a.cost_usd, b.cost_usd) {
                (None, None) => None,
                (left, right) => Some(left.unwrap_or(0.0) + right.unwrap_or(0.0)),
            },
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bot that stopped to announce the next stage — the owner's screenshot, in one line.
    #[test]
    fn a_turn_that_ends_on_a_promise_is_unfinished() {
        assert_eq!(
            promise_in_tail("I've read the files.\n\nI'll now start the build."),
            Some("i'll now")
        );
        assert!(promise_in_tail("Next, I will run the test suite.").is_some());
        assert!(promise_in_tail("Let me add the missing import first.").is_some());
        assert!(promise_in_tail("Next step: wire the route into main.rs.").is_some());
    }

    /// The reply that completed the work is never pushed on, whatever it mentions doing next.
    #[test]
    fn a_finished_report_is_not_continued() {
        assert_eq!(promise_in_tail("Done — here is the result: 42."), None);
        assert_eq!(promise_in_tail("Build finished. Results: all green."), None);
        assert_eq!(promise_in_tail("All set: the file is written."), None);
    }

    /// A question is the owner's turn; it is the right reason to stop.
    #[test]
    fn a_question_to_the_owner_is_not_continued() {
        assert_eq!(promise_in_tail("I can run the migration. Want me to go ahead?"), None);
        assert_eq!(promise_in_tail("Let me know if you want the build too."), None);
    }

    /// Two continuations, then the host stops: a model stuck in a loop must not bill forever.
    #[test]
    fn the_cap_holds_at_two() {
        let reply = "I'll now start the build.";
        assert!(should_continue("end_turn", 0, false, true, 0, DEFAULT_MAX, reply).is_some());
        assert!(should_continue("end_turn", 0, false, true, 1, DEFAULT_MAX, reply).is_some());
        assert!(should_continue("end_turn", 0, false, true, 2, DEFAULT_MAX, reply).is_none());
    }

    /// A Stop is the owner's decision; a cancelled turn is never continued.
    #[test]
    fn a_cancelled_turn_never_continues() {
        let reply = "I'll now start the build.";
        assert!(should_continue("cancelled", 0, false, true, 0, DEFAULT_MAX, reply).is_none());
        assert!(should_continue("end_turn", 0, true, true, 0, DEFAULT_MAX, reply).is_none());
    }

    /// Nor is a turn that ended on an error, a truncation, or with a card waiting for an answer.
    #[test]
    fn only_a_clean_end_turn_can_continue() {
        let reply = "I'll now start the build.";
        assert!(should_continue("max_tokens", 0, false, true, 0, DEFAULT_MAX, reply).is_none());
        assert!(should_continue("refusal", 0, false, true, 0, DEFAULT_MAX, reply).is_none());
        assert!(should_continue("end_turn", 1, false, true, 0, DEFAULT_MAX, reply).is_none());
    }

    /// A bot the owner switched off is left alone — the switch is per bot, not per host.
    #[test]
    fn a_disabled_bot_never_continues() {
        let reply = "I'll now start the build.";
        assert!(should_continue("end_turn", 0, false, false, 0, DEFAULT_MAX, reply).is_none());
    }

    /// `0` in the environment means off, and the hard ceiling clamps a typo.
    #[test]
    fn the_knob_is_bounded() {
        let saved = std::env::var("DUNE_AUTO_CONTINUE_MAX").ok();
        std::env::set_var("DUNE_AUTO_CONTINUE_MAX", "100");
        assert_eq!(max_per_turn(), HARD_MAX);
        std::env::set_var("DUNE_AUTO_CONTINUE_MAX", "0");
        assert_eq!(max_per_turn(), 0);
        std::env::set_var("DUNE_AUTO_CONTINUE_MAX", "nonsense");
        assert_eq!(max_per_turn(), DEFAULT_MAX);
        match saved {
            Some(value) => std::env::set_var("DUNE_AUTO_CONTINUE_MAX", value),
            None => std::env::remove_var("DUNE_AUTO_CONTINUE_MAX"),
        }
    }

    /// Usage is summed, and "nobody measured" stays `None` rather than turning into zero.
    #[test]
    fn usage_adds_up_across_a_continuation() {
        let a = TurnUsage { input_tokens: 10, output_tokens: 2, total_tokens: 12, cost_usd: None };
        let b = TurnUsage { input_tokens: 5, output_tokens: 3, total_tokens: 8, cost_usd: Some(0.5) };
        let sum = merge_usage(Some(a), Some(b)).expect("measured");
        assert_eq!(sum.input_tokens, 15);
        assert_eq!(sum.total_tokens, 20);
        assert_eq!(sum.cost_usd, Some(0.5));
        assert!(merge_usage(None, None).is_none());
    }
}
