//! Does an engine answer on the address this host is configured with?
//!
//! `/v1/health`'s `ws` is a promise: the apps dial a WebSocket when they read `true` and retry for
//! as long as the dial fails. The same question decides whether a room route translates to the
//! engine or answers from this host's own `bridge.db` (`crate::rooms_host::engine_host`). The
//! address in `DUNED_ENGINE_WS` is a *setting* — every host has one, including the direct install
//! with no engine anywhere — so answering from the setting is what promised a socket that could not
//! exist, sent the phone into a reconnect storm, and hidden the owner's rooms behind
//! `502 engine unreachable`.
//!
//! This asks the socket instead: a short TCP connect, the same probe the display backend makes at
//! boot ([`crate::display_host::engine_listening`]). A host with no engine, a refused connection and
//! an unreachable address all answer `false`. The answer is cached for [`CACHE_TTL`] because health
//! is polled and a poll must not open a socket every time; the cache is keyed by address and short
//! enough that a route still stops promising a listener that has gone away.

use std::sync::Mutex;
use std::time::{Duration, Instant};

/// How long one answer is reused. Short on purpose: `ws` is a promise about a socket *now*, and a
/// one-second-old `true` for an engine that just died is a much smaller problem than a phone that
/// keeps dialling a socket that was never there.
pub(crate) const CACHE_TTL: Duration = Duration::from_secs(3);

/// One `(address, when, answer)` — a cache of one, because a host has one engine address and two
/// addresses in one process would only be a test fixture.
#[derive(Debug)]
struct Cached {
    address: String,
    at: Instant,
    answering: bool,
}

/// Whether an engine is answering, with the last answer kept for [`CACHE_TTL`].
///
/// Lives on `AppState` so the cache belongs to the host that owns the address, and so a test can
/// build one with its own TTL instead of sleeping for the production one.
#[derive(Debug)]
pub struct EngineProbe {
    ttl: Duration,
    last: Mutex<Option<Cached>>,
}

impl Default for EngineProbe {
    fn default() -> Self {
        Self::new(CACHE_TTL)
    }
}

impl EngineProbe {
    pub(crate) fn new(ttl: Duration) -> Self {
        Self { ttl, last: Mutex::new(None) }
    }

    /// True only when something accepts a TCP connection at `engine_ws` (a `ws://host:port/…`
    /// URL) within the probe's timeout. Blocking: the caller runs it off the async workers.
    ///
    /// A poisoned cache is not a reason for health to fail — the lock only ever guards a copy of
    /// an answer, so a poisoned one is simply skipped and the socket asked again.
    pub fn answering(&self, engine_ws: &str) -> bool {
        if let Ok(last) = self.last.lock() {
            if let Some(cached) = last.as_ref() {
                if cached.address == engine_ws && cached.at.elapsed() < self.ttl {
                    return cached.answering;
                }
            }
        }
        let answering = crate::display_host::engine_listening(engine_ws);
        if let Ok(mut last) = self.last.lock() {
            *last = Some(Cached {
                address: engine_ws.to_string(),
                at: Instant::now(),
                answering,
            });
        }
        answering
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// A port nothing is listening on: bound once to let the OS pick it, then released.
    fn closed_address() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        format!("ws://{addr}/api/ws")
    }

    #[test]
    fn health_probe_says_false_when_nothing_listens() {
        let probe = EngineProbe::default();
        assert!(!probe.answering(&closed_address()), "a closed port is not an engine");
        assert!(!probe.answering("not a url"), "an unparseable address is not an engine");
    }

    #[test]
    fn health_probe_says_true_while_a_listener_answers() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let probe = EngineProbe::default();
        assert!(probe.answering(&url), "a listener that accepts is the socket the app dials");
        assert!(probe.answering(&url), "the cached answer is the same one");
    }

    #[test]
    fn health_probe_says_false_for_an_address_that_refuses() {
        // Set, resolvable, and refusing: the case a configured URL cannot tell from a live engine.
        let probe = EngineProbe::default();
        assert!(!probe.answering(&closed_address()));
    }

    #[test]
    fn health_probe_does_not_reuse_one_addresses_answer_for_another() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let live = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let probe = EngineProbe::default();
        assert!(probe.answering(&live));
        assert!(!probe.answering(&closed_address()), "the cache is keyed by address");
    }

    #[test]
    fn health_probe_stops_saying_true_once_the_listener_goes_away() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}/api/ws", listener.local_addr().unwrap());
        let probe = EngineProbe::new(Duration::from_millis(100));
        assert!(probe.answering(&url));
        drop(listener);
        // For the length of the cache the old promise stands — that is what the cache is for.
        assert!(probe.answering(&url), "a fresh answer outlives the connect for one TTL");

        // And then it must stop: bounded wait, not an assumption about scheduling.
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if !probe.answering(&url) {
                break;
            }
            assert!(Instant::now() < deadline, "the cache kept promising a dead listener");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
