"""A turn's words reach a subscriber that arrived late, and the app subscribes before it sends.

Two reports from the owner's app log are the specification here:

```
17:39:03 · session turn stream open: GET /v1/bots/atlas/events, HTTP 200 after 15079 ms
17:39:23 · session GET /v1/bots/atlas/events has carried nothing for 20s — the turn is still working
17:35:29 · session first delta for aria after 19579 ms (from message.start)
```

The daemon published the turn to nobody (frames go only to attached subscribers), and the app had
re-dialled itself into a stream that opened after the words were gone. So the contract is now:

* every frame carries an `id:`, the daemon keeps a bounded ring per bot, and a subscriber that
  arrives late — mid-turn, or just after a turn ended — is handed the frames it missed;
  `Last-Event-ID` resumes exactly where a client stopped;
* an idle stream carries a heartbeat comment, so "quiet" and "dead" cannot be confused;
* the app awaits the stream being **open** before it POSTs, keeps one stream per bot instead of one
  per turn, and never re-dials a quiet one;
* one line per turn reports where the time went, on both sides.

Swift does not build on this host, so the app-side checks read the source — the same convention as
`test_bot_events_client.py`, whose framing tests already exercise the parser this rides on.
"""

from __future__ import annotations

import pathlib
import re
import unittest

ROOT = pathlib.Path(__file__).resolve().parents[1]
TURN = (ROOT / "duned" / "src" / "harness_turn.rs").read_text(encoding="utf-8")
HARNESS = (ROOT / "duned" / "src" / "harness" / "mod.rs").read_text(encoding="utf-8")
WARM = (ROOT / "duned" / "src" / "harness" / "warm.rs").read_text(encoding="utf-8")
CLIENT = (ROOT / "Sources" / "DuneKit" / "BotEventsClient.swift").read_text(encoding="utf-8")
MODEL = (ROOT / "Sources" / "DuneAppKit" / "AppModel.swift").read_text(encoding="utf-8")
ROUTES = (ROOT / "duned" / "src" / "main.rs").read_text(encoding="utf-8")


def block(source: str, start: str, end: str) -> str:
    """The text between two anchors, or "" when one is gone (so a removed guard fails the test that
    names it, not the import of the whole file)."""
    if start not in source:
        return ""
    tail = source.split(start, 1)[1]
    return tail.split(end, 1)[0] if end in tail else tail


class EveryFrameIsNumbered(unittest.TestCase):
    def test_the_stream_event_carries_an_id(self) -> None:
        self.assertIn("fn frame_event(frame: Frame) -> SseEvent {", TURN)
        frame_event = block(TURN, "fn frame_event(frame: Frame) -> SseEvent {", "\n}\n")
        self.assertIn(".event(frame.name)", frame_event)
        self.assertIn(".id(frame.id.to_string())", frame_event)
        self.assertIn(".data(frame.payload)", frame_event)

    def test_a_frame_is_numbered_before_it_is_sent(self) -> None:
        record = block(TURN, "fn record(&mut self, name: &str, payload: &str) -> Frame {", "\n    }\n")
        self.assertIn("let id = self.next_id;", record)
        self.assertIn("self.next_id += 1;", record)
        # The ring and the live fan-out get the same numbered frame, in that order.
        publish = block(TURN, "fn publish(&self, bot: &str, name: &str, payload: &Value) {", "\n    }\n")
        self.assertIn("let frame = log.record(name, &payload.to_string());", publish)
        self.assertIn("let _ = log.sender.send(frame);", publish)


class TheRingIsBounded(unittest.TestCase):
    def test_both_caps_exist_and_the_newest_is_kept(self) -> None:
        self.assertIn("pub const EVENT_RING_FRAMES: usize = 256;", TURN)
        self.assertIn("pub const EVENT_RING_BYTES: usize = 1 << 20;", TURN)
        record = block(TURN, "fn record(&mut self, name: &str, payload: &str) -> Frame {", "\n    }\n")
        self.assertIn("while self.ring.len() > EVENT_RING_FRAMES", record)
        self.assertIn("self.bytes > EVENT_RING_BYTES && self.ring.len() > 1", record,
                      "the newest frame is never evicted: it usually is `message.done`")
        self.assertIn("self.bytes -= dropped.name.len() + dropped.payload.len();", record,
                      "the byte cap is measured, not estimated")


class ReplayAnswersWhatWasMissed(unittest.TestCase):
    def test_last_event_id_is_read_from_the_route(self) -> None:
        self.assertIn('.get("last-event-id")', TURN)
        self.assertIn('and_then(|value| value.trim().parse::<u64>().ok());', TURN)
        # Registered as a GET on the same route the apps dial.
        self.assertIn('.route("/v1/bots/{profile}/events", get(harness_turn::events))', ROUTES)

    def test_the_route_subscribes_before_it_snapshots(self) -> None:
        events = block(TURN, "pub async fn events(", "\n}\n")
        subscribe = events.index("let receiver = hub().channel(&bot).subscribe();")
        snapshot = events.index("let replay = hub().replay(&bot, last_id);")
        self.assertLess(subscribe, snapshot,
                        "subscribe first, snapshot second: the overlap is dropped by id, a frame "
                        "published in between cannot be lost")

    def test_the_replay_rules_are_the_three_cases(self) -> None:
        replay = block(TURN, "fn replay(&self, bot: &str, last_event_id: Option<u64>) -> Replay {",
                       "\n    }\n")
        # 1. a client that names an id gets everything after it;
        self.assertIn("Some(id) => id.saturating_add(1),", replay)
        # 2. a client with no id that arrives mid-turn gets the running turn from its start, and
        # 3. an idle bot owes a new stream nothing — a finished turn is the transcript's job.
        self.assertIn("None => log.turn_start.unwrap_or(log.next_id),", replay)
        # A finished turn never replays itself into a fresh stream.
        self.assertNotIn("last_turn", TURN)
        self.assertIn('"turn.idle" => {', TURN)
        self.assertIn("self.turn_start = None;", TURN)

    def test_a_rolled_over_buffer_says_what_it_lost(self) -> None:
        replay = block(TURN, "fn replay(&self, bot: &str, last_event_id: Option<u64>) -> Replay {",
                       "\n    }\n")
        self.assertIn("Some(oldest) if from < oldest => Some(Gap { from, oldest }),", replay)
        stream = block(TURN, "fn event_stream(", "\n    tokio_stream_from(rx)\n")
        self.assertIn('SseEvent::default().event("replay.gap")', stream)
        self.assertIn("rolled \\", stream, "the sentence says where the rest is")
        self.assertIn("GET /v1/bots/{bot}/messages", stream)



class TheIdleStreamSaysItIsAlive(unittest.TestCase):
    def test_the_heartbeat_is_five_seconds_and_a_comment(self) -> None:
        # Five seconds, not ten. Ten seconds was the whole fault: a client that counts bytes (and
        # re-dials a stream silent for its own timeout) sat exactly one dropped write away from
        # re-dialling a healthy stream, and the app's own log shows it giving up at 41 s.
        self.assertIn("pub const EVENT_HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(5);", TURN)
        events = block(TURN, "pub async fn events(", "\n}\n")
        self.assertIn("event_stream(bot, receiver, replay, heartbeat())", events,
                      "the stream is not handed the heartbeat interval")
        self.assertNotIn(".keep_alive(", events,
                         "a second timer writing its own comment is one writer too many")

    def test_the_interval_is_a_knob_with_a_floor_and_a_ceiling(self) -> None:
        heartbeat = block(TURN, "fn heartbeat() -> std::time::Duration {", "\n}\n")
        self.assertIn('std::env::var("DUNE_EVENTS_HEARTBEAT")', heartbeat)
        self.assertIn(".map(|s| std::time::Duration::from_secs(s.clamp(1, EVENT_HEARTBEAT.as_secs())))",
                      heartbeat,
                      "a zero interval is a busy loop, and one over five seconds is the fault itself")
        self.assertIn(".unwrap_or(EVENT_HEARTBEAT)", heartbeat)

    def test_the_app_treats_missing_heartbeats_as_death_and_nothing_else(self) -> None:
        self.assertIn("public static let heartbeatTimeout: TimeInterval = 30", CLIENT)
        stale = block(CLIENT, "private func streamIsStale(bot: String, generation gen: Int) -> Bool {",
                      "\n    }\n")
        self.assertIn("lastByteInstant.duration(to: .now)", stale, "monotonic heartbeat clock")
        self.assertIn("silent >= .seconds(Int(Self.heartbeatTimeout))", stale)
        # A line of any kind resets the clock, including a comment.
        self.assertIn("lastByteAt = Date()", block(
            CLIENT, "for try await byte in bytes {", "if let id = parser.lastEventID { resumeID = id }"))
        # And the quiet logger does not re-dial.
        quiet = block(CLIENT, "private func noteQuietStream(bot: String) {", "\n    }\n")
        self.assertNotIn("redial", quiet)


class TheTurnSaysWhereItsTimeWent(unittest.TestCase):
    def test_one_line_per_turn_with_every_stage(self) -> None:
        log = block(HARNESS, "fn log(&self, bot: &binding::BoundBot, outcome: Option<&TurnOutcome>) {",
                    "\n    }\n")
        for field_name in ("spawn_ms", "initialize_ms", "session_new_ms", "session_reuse",
                           "prompt_bytes", "first_token_ms", "first_text_ms", "total_ms"):
            self.assertIn(f"{field_name}=", log, f"the turn line must report {field_name}")
        self.assertIn('"duned turn bot={} driver={} child={} session_reuse={}', log)
        self.assertIn('if self.warm { "warm" } else { "cold" }', log)

    def test_the_stages_are_measured_where_they_happen(self) -> None:
        # spawn and initialize are timed around the two calls, and a warm turn pays neither.
        self.assertIn("timing.spawn = started.elapsed();", HARNESS)
        self.assertIn("timing.initialize = started.elapsed();", HARNESS)
        self.assertIn("let session_started = Instant::now();", HARNESS)
        self.assertIn(
            "timing.session_new = if timing.session_reuse { std::time::Duration::ZERO } else { session_started.elapsed() };",
            HARNESS,
            "a reused live session did no session setup and must report zero",
        )
        # `first_token` is the model's first word of any kind; `first_text` only the answer.
        notes = block(HARNESS, "fn note_first_text(timing: &mut TurnTiming", "\n}\n")
        self.assertIn("acp::UpdateClass::AssistantText => {", notes)
        self.assertIn("timing.note_text();", notes)
        self.assertIn("acp::UpdateClass::Thought => timing.note_token(),", notes,
                      "reasoning starts the clock but is never the answer")

    def test_the_prompt_size_is_what_was_sent(self) -> None:
        self.assertIn("timing.prompt_bytes = blocks", HARNESS)
        self.assertIn('.filter_map(|block| block.get("text").and_then(Value::as_str))', HARNESS)

    def test_the_app_logs_its_own_stages(self) -> None:
        self.assertIn('"turn stage bot=', CLIENT)
        for field_name in ("stream_open_ms", "post_ms", "first_delta_ms"):
            self.assertIn(f"{field_name}=", CLIENT, f"the app's stage line must report {field_name}")
        self.assertIn("streamOpenMs = Self.milliseconds(since: dialStartedAt, to: Date())", CLIENT)
        self.assertIn("postMs = Self.milliseconds(since: postAt ?? Date(), to: Date())", CLIENT)


class TheSessionOutlivesTheTurn(unittest.TestCase):
    def test_a_live_session_is_prompted_instead_of_a_new_one(self) -> None:
        resumed = block(HARNESS, "let resumed = match live.as_deref() {", "\n    };\n")
        self.assertIn("timing.session_reuse = true;", resumed)
        self.assertIn("Some(id.to_string())", resumed)
        # Only a fresh child reaches `session/load` / `session/new`.
        self.assertIn("None => match ctx.resume.as_deref() {", resumed)
        self.assertIn("timing.session_reuse = true;", HARNESS)
        self.assertIn("session_reuse: false,", HARNESS, "the default is a cold session")
        self.assertIn("let session_id = match &resumed {", HARNESS)

    def test_a_session_is_only_reused_in_its_own_conversation(self) -> None:
        offered = block(HARNESS, "let offered = warm", "\n    let (client, initialized, mcp_host)");
        self.assertIn('.filter(|link| ctx.conversation.is_empty() || link.conversation == ctx.conversation)',
                      offered,
                      "a reset starts a new conversation id, so the old session is not offered")

    def test_the_bearer_is_renewed_not_replaced(self) -> None:
        # ACP cannot change a session's mcpServers, so the token must survive the turn; only its
        # grant is refreshed.
        self.assertIn("Some((session, token, _)) if host.store().renew(token, grant.clone()) =>",
                      HARNESS)
        self.assertIn("(host.store().issue_value(grant.clone()), None)", HARNESS)
        self.assertIn("pub fn renew(&self, token: &str, grant: Grant) -> bool {", (ROOT / "duned" / "src" / "harness" / "mcp_host.rs").read_text(encoding="utf-8"))
        self.assertIn("pub fn issue_value(self: &Arc<Self>, grant: Grant) -> String {",
                      (ROOT / "duned" / "src" / "harness" / "mcp_host.rs").read_text(encoding="utf-8"))

    def test_a_warm_child_is_one_per_bot_and_never_crosses(self) -> None:
        self.assertIn("pub fn take(&self, bot: &str, driver: &str) -> Option<Warm> {", WARM)
        take = block(WARM, "fn take(&self, bot: &str, driver: &str) -> Option<Warm> {", "\n    }\n")
        self.assertIn("warm.bot == bot", take, "one bot's child must never answer another's turn")
        self.assertIn("warm.driver == driver", take, "a binding edited between turns gets a fresh child")
        self.assertIn("!warm.client.is_closed()", take, "a dead child is respawned, not reused")
        self.assertIn("warm.idle_for() < self.idle", take)

    def test_pooling_can_be_turned_off_and_nothing_is_kept_forever(self) -> None:
        self.assertIn('std::env::var("DUNE_HARNESS_WARM_IDLE")', WARM)
        self.assertIn("pub const DEFAULT_IDLE: Duration = Duration::from_secs(900);", WARM)
        self.assertIn("fn enabled(&self) -> bool {\n        !self.idle.is_zero()", WARM)
        # A swweeper ends a child nobody speaks to again, on the same window.
        self.assertIn("let closed = inner.sweep().await;", WARM)
        self.assertIn("warm.close().await;", WARM)

    def test_nothing_is_parked_after_a_turn_that_failed_or_was_cancelled(self) -> None:
        keep = block(HARNESS, "let reusable = result.is_ok()", "\n    if !parked {")
        self.assertIn("!ctx.cancel.cancelled()", keep)
        self.assertIn("!client.is_closed()", keep)
        self.assertIn("!used.session.is_empty()", keep)
        self.assertIn("host.store().revoke(&used.token);", HARNESS,
                      "a token must not outlive the session it was minted for")
        self.assertIn("host.stop();", HARNESS)


class TheAppSubscribesBeforeItSends(unittest.TestCase):
    def test_the_send_path_waits_for_the_stream_to_open(self) -> None:
        submit = block(MODEL, "private func submitTurn(sid: SessionID, text: String) async throws {",
                       "/// Point the event stream at the bot on screen.")
        self.assertIn("try await events.ensureStream(bot: bot, session: sid)", submit)
        self.assertLess(submit.index("ensureStream"), submit.index("events.send(bot: bot, text: text)"),
                        "the POST must not beat the dial")
        # And the client's `ensureStream` really waits: it parks a continuation the dial resumes.
        ensure = block(CLIENT, "public func ensureStream(bot: String, session attribution: SessionID) async throws {",
                       "\n    }\n")
        self.assertIn("withCheckedThrowingContinuation", ensure)
        self.assertLess(ensure.index("startSubscription(bot: name, session: attribution)"),
                        ensure.index("if streamOpen {"),
                        "only the selected stream can release this send")
        self.assertIn("if streamOpen {\n                    continuation.resume()\n                } else {\n                    openWaiters[id] = continuation", ensure)
        read = block(CLIENT, "private func read(bot: String, generation gen: Int) async throws {",
                     "private func failOpenWaiters(")
        open_stream = read.index("endpoint.credential.openStream(request)")
        ownership = read.index("guard gen == generation, !Task.isCancelled else", open_stream)
        response = read.index("guard http.statusCode == 200 else", ownership)
        resume = read.index("for waiter in opened.values { waiter.resume() }", response)
        self.assertLess(ownership, resume, "a replaced dial must not release the current subscription")

    def test_a_send_still_happens_when_the_stream_cannot_open(self) -> None:
        submit = block(MODEL, "private func submitTurn(sid: SessionID, text: String) async throws {",
                       "/// Point the event stream at the bot on screen.")
        catch = block(submit, "} catch {", "}\n        harnessStreamBot = bot")
        self.assertIn("the daemon replays the turn", catch,
                      "the words are not the stream's hostage: the ring covers a stream that failed")

    def test_one_stream_per_bot_not_one_per_turn(self) -> None:
        # `start` is idempotent for the same bot and conversation.
        start = block(CLIENT, "public func start(bot: String, session attribution: SessionID) async {",
                      "/// Subscribe **and wait until the stream is open**")
        self.assertIn("if subscribed == name, self.attribution == attribution, pump != nil { return }", start)
        # The pump is created by `start` and by `redial` — never by a send. A per-turn dial would put
        # a third `pump = Task {` in the send path.
        self.assertEqual(len(re.findall(r"pump = Task \{", CLIENT)), 2,
                         "one long-lived pump, re-dialled in place rather than rebuilt per turn")
        # And a turn does not stop the stream it is about to read.
        submit = block(MODEL, "private func submitTurn(sid: SessionID, text: String) async throws {",
                       "/// Point the event stream at the bot on screen.")
        self.assertNotIn("events.stop()", submit)
        self.assertNotIn("events.redial()", submit)

    def test_a_quiet_stream_is_not_re_dialled(self) -> None:
        # The model's silence clock never re-dials: a quiet turn is still working, and the events
        # client re-dials only on a dead stream (no heartbeat), never on quiet frames.
        silence = block(MODEL, "func noteWireSilence() async {", "\n    }\n")
        self.assertNotIn("redial", silence)
        self.assertIn("quiet-stream notice only", silence)
        self.assertIn("public static let quietStreamThreshold: TimeInterval = 20", CLIENT)
        watchdog = block(CLIENT, "let watchdog = Task { [weak self] in", "\n        }\n")
        self.assertIn("await self?.noteQuietStream(bot: bot, generation: gen)", watchdog)
        self.assertIn("await self?.redialIfStale(bot: bot, generation: gen)", watchdog)
        self.assertNotIn("await self?.redial()", watchdog,
                         "do not re-dial in a separate actor turn after a heartbeat check")
        atomic = block(CLIENT, "private func redialIfStale(bot: String, generation gen: Int) -> Bool {",
                       "\n    }\n")
        self.assertLess(atomic.index("guard streamIsStale(bot: bot, generation: gen)"),
                        atomic.index("redialCurrentSubscription()"))
        self.assertNotIn("await ", atomic)
        stale = block(CLIENT, "private func streamIsStale(bot: String, generation gen: Int) -> Bool {",
                      "\n    }\n")
        self.assertIn("guard gen == generation, subscribed == bot, streamOpen", stale)
        self.assertIn("guard silent >= .seconds(Int(Self.heartbeatTimeout))", stale,
                      "the 20-second quiet note is not a re-dial trigger")


if __name__ == "__main__":
    unittest.main()
