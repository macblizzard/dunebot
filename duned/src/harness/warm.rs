//! The warm child **and its live session**: one ACP process per bot, kept between turns.
//!
//! A turn used to spawn a driver, `initialize` it, run `session/new`, prompt, and kill it — every
//! time. Two of those are the expensive part, and they are expensive in different ways:
//!
//! * **the process** — `opencode` boots in a fraction of a second, so a warm process on its own
//!   saves little;
//! * **the session** — `session/new` re-establishes the provider conversation, so the model's prompt
//!   cache is cold and the whole context is sent again. A fresh session every message is why the
//!   second message costs what the first did.
//!
//! So what is parked here is the child **with its live session**: the next turn sends its prompt on
//! the same ACP session id, with the same MCP host and bearer the session was created with (ACP has
//! no "update the tools" call, so a reused session can only ever talk to the server it was born
//! with). The per-turn authority — attachments, model, grant issue time — is refreshed on that
//! bearer each turn (`TokenStore::renew`).
//!
//! Three rules make it safe:
//!
//! * **One bot, one child, one session.** The key is the bot id; the driver id is checked on the way
//!   out. A child carries a session table, a workspace and an environment, and one bot's child must
//!   never answer another's turn.
//! * **A dead child is not reused.** `AcpClient::is_closed` is the reader's own verdict (EOF on the
//!   pipe). A child that died is dropped here and the next turn spawns fresh — the same "the next
//!   send respawns" the cold path always had.
//! * **Nothing is kept for ever.** An entry expires `DUNE_HARNESS_WARM_IDLE` seconds after its last
//!   turn (default [`DEFAULT_IDLE`]); a sweeper closes expired children even if the bot is never
//!   spoken to again, and `0` disables pooling entirely.
//!
//! A session is only reused when it belongs to the **same conversation** the turn is speaking in: a
//! `/conversation/reset` starts a new conversation id, so the old session is not offered and the turn
//! opens a new one. A turn that failed, was cancelled, or whose child closed never parks anything.
//!
//! The saving is reported per turn by the harness's own timing line (`child=cold|warm`,
//! `session_reuse=`, `spawn_ms`, `initialize_ms`, `session_new_ms`, `prompt_bytes`,
//! `first_token_ms`).

use super::acp::{self, AcpClient};
use super::mcp_host::McpHost;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long an idle child is kept, in seconds, unless `DUNE_HARNESS_WARM_IDLE` says otherwise.
///
/// This is the window that decides whether the **next** message starts at `session/prompt` or pays
/// `spawn` + `initialize` + `session/new` again. It has to cover a person, not a script: reading an
/// answer, thinking about it and typing the next question takes minutes. At 60 s a measured live
/// host was cold on *every* turn — the log shows `child=cold session_reuse=false spawn_ms=1
/// initialize_ms=1304 session_new_ms=2547` on turns two minutes apart, i.e. the pool existed and
/// never once applied. Fifteen minutes covers a conversation; the sweeper still closes what nobody
/// comes back to, and [`DEFAULT_MAX_CHILDREN`] bounds how many processes that can be.
pub const DEFAULT_IDLE: Duration = Duration::from_secs(900);

/// How many children the pool keeps at once, unless `DUNE_HARNESS_WARM_MAX` says otherwise.
///
/// A host with twenty bots must not hold twenty agent processes: what is worth keeping is the bots
/// somebody is actually talking to. Beyond this the child parked longest ago is closed (see
/// [`Inner::put`]), so the bot that just spoke is never the one evicted. Four opencode processes
/// measured ~90 MB resident each on the reference host.
pub const DEFAULT_MAX_CHILDREN: usize = 4;

/// A live ACP session, in a live child, with the MCP host and bearer it was created with.
///
/// The three go together: the session's `mcpServers` entry names this URL and this bearer, and ACP
/// cannot change either afterwards. Keeping the session therefore means keeping the host serving and
/// the token live, which is why they are one value rather than three fields a caller could split.
pub struct SessionLink {
    pub host: Arc<McpHost>,
    pub token: String,
    pub session: String,
    /// The session's `configOptions` as its `session/new` reply carried them. A warm turn sets the
    /// owner's reasoning switch on the reused session, and this is the only list of what it accepts.
    pub config_options: Vec<serde_json::Value>,
    /// The conversation the session is speaking in (`harness-<bot>`, or `conversation-<token>` after
    /// a reset). A turn only reuses a link whose conversation is its own.
    pub conversation: String,
}

/// One live child, parked between turns.
pub struct Warm {
    pub client: Arc<AcpClient>,
    /// What the child negotiated. Reused with the child: `initialize` is a property of the process,
    /// so asking a live one again would be the very round trip this pool exists to save.
    pub initialized: acp::InitializeResult,
    pub driver: String,
    pub bot: String,
    /// The session this child is holding open, when one is. `None` means "the child is warm, the
    /// session is not": the next turn opens a session on it and links that one instead.
    pub link: Option<SessionLink>,
    since: Instant,
}

impl Warm {
    pub fn new(
        bot: impl Into<String>,
        driver: impl Into<String>,
        client: Arc<AcpClient>,
        initialized: acp::InitializeResult,
    ) -> Self {
        Self {
            client,
            initialized,
            driver: driver.into(),
            bot: bot.into(),
            link: None,
            since: Instant::now(),
        }
    }

    /// Attach the session this child now holds open (or replace an older one).
    pub fn holding(mut self, link: SessionLink) -> Self {
        self.link = Some(link);
        self
    }

    fn idle_for(&self) -> Duration {
        self.since.elapsed()
    }

    /// End everything this entry owns: the child (kill ladder) and the MCP host behind its session.
    /// The token is revoked here too — nothing else can reach this link once the entry is gone.
    pub async fn close(&self) {
        if let Some(link) = self.link.as_ref() {
            link.host.store().revoke(&link.token);
            link.host.stop();
        }
        let _ = self.client.close().await;
    }
}

/// The shared state. `Pool` is a handle to it, so the sweeper can own the same state the turns use
/// without borrowing the handle that was used to start it.
struct Inner {
    idle: Duration,
    /// How many children may be parked at once. `0` is read as unlimited (an operator who wants
    /// every bot warm says so with `DUNE_HARNESS_WARM_MAX=0`, and only the idle window bounds it).
    max: usize,
    entries: Mutex<HashMap<String, Warm>>,
    /// Set once the sweeper was started, so however many turns race to park a child first, exactly
    /// one sweeper runs.
    sweeper: Mutex<bool>,
}

impl Inner {
    fn lock<T>(guard: Result<T, std::sync::PoisonError<T>>) -> T {
        // A poisoned lock is a panic in another publisher. A parked child is not worth aborting the
        // process for; the entries are taken back and the pool carries on.
        guard.unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn enabled(&self) -> bool {
        !self.idle.is_zero()
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        Self::lock(self.entries.lock()).len()
    }

    fn take(&self, bot: &str, driver: &str) -> Option<Warm> {
        if !self.enabled() {
            return None;
        }
        let warm = Self::lock(self.entries.lock()).remove(bot)?;
        let usable = warm.bot == bot
            && warm.driver == driver
            && !warm.client.is_closed()
            && warm.idle_for() < self.idle;
        if usable {
            return Some(warm);
        }
        // Nobody is waiting on it: closing is the honest way to end it, and dropping the last `Arc`
        // after that is what kills the process (the child is spawned with `kill_on_drop`).
        tokio::spawn(async move {
            warm.close().await;
        });
        None
    }

    /// The session the parked child is already holding open, or `None` when there is nothing parked.
    ///
    /// This is the pre-warm's "is this bot already covered?" — asked **without** taking anything, so
    /// it never disturbs the turn that will claim the entry. It reads the same three facts `take`
    /// decides on (bot, driver, liveness, window) and leaves the entry where it is, and it answers
    /// the **session id** rather than a boolean: a pre-warm that finds one answers *that* session
    /// instead of spawning a second, and a repeat call that said `already_warm` with an empty
    /// `session` would look to a client — and to whoever greps the host log — like a fresh session
    /// that has no id yet.
    fn peek_session(&self, bot: &str, driver: &str) -> Option<String> {
        if !self.enabled() {
            return None;
        }
        let entries = Self::lock(self.entries.lock());
        let warm = entries.get(bot)?;
        let usable = warm.driver == driver && !warm.client.is_closed() && warm.idle_for() < self.idle;
        if !usable {
            return None;
        }
        warm.link.as_ref().map(|link| link.session.clone())
    }

    /// Whether this bot has a warm child **with a live session** parked right now.
    ///
    /// Not the same question as "is it answering" (`harness_turn::is_running`): a parked child
    /// outlives a turn by design (`DEFAULT_IDLE`, fifteen minutes), so a roster that called this
    /// "answering" would show a thinking badge across the whole idle gap. This is the `live` flag.
    fn is_warm(&self, bot: &str) -> bool {
        if !self.enabled() {
            return false;
        }
        let entries = Self::lock(self.entries.lock());
        match entries.get(bot) {
            Some(warm) => {
                !warm.client.is_closed() && warm.idle_for() < self.idle && warm.link.is_some()
            }
            None => false,
        }
    }

    fn put(&self, warm: Warm) -> bool {
        if !self.enabled() || warm.client.is_closed() {
            return false;
        }
        // A replaced entry still owns a child: close it rather than leak it.
        let previous = {
            let mut entries = Self::lock(self.entries.lock());
            // The pool is for the bots somebody is talking to, so a full pool evicts the child that
            // has been parked longest — never the one that was just spoken to. An entry already
            // parked for this bot is replaced below instead of counting against the cap.
            if self.max > 0 && !entries.contains_key(&warm.bot) {
                while entries.len() >= self.max {
                    let oldest = entries
                        .iter()
                        .min_by_key(|(_, warm)| warm.since)
                        .map(|(bot, _)| bot.clone());
                    let Some(oldest) = oldest else { break };
                    let evicted = entries.remove(&oldest);
                    if let Some(evicted) = evicted {
                        tokio::spawn(async move {
                            evicted.close().await;
                        });
                    }
                }
            }
            entries.insert(warm.bot.clone(), warm)
        };
        if let Some(previous) = previous {
            tokio::spawn(async move {
                previous.close().await;
            });
        }
        true
    }

    async fn sweep(&self) -> usize {
        let expired: Vec<Warm> = {
            let mut entries = Self::lock(self.entries.lock());
            let due: Vec<String> = entries
                .iter()
                .filter(|(_, warm)| warm.idle_for() >= self.idle)
                .map(|(bot, _)| bot.clone())
                .collect();
            due.into_iter().filter_map(|bot| entries.remove(&bot)).collect()
        };
        let count = expired.len();
        for warm in expired {
            warm.close().await;
        }
        count
    }

    /// Close every parked child speaking `driver`, without touching another driver's bots.
    ///
    /// This is what an update calls: a parked child is the previous binary, still running, and a turn
    /// that claimed it would keep using the version the update just replaced. The entries are removed
    /// under the lock and closed outside it, so a turn claiming one at the same moment either gets it
    /// before it is dropped or spawns a fresh child — never a half-closed one.
    async fn close_driver(&self, driver: &str) -> usize {
        let dropped: Vec<Warm> = {
            let mut entries = Self::lock(self.entries.lock());
            let owned: Vec<String> = entries
                .iter()
                .filter(|(_, warm)| warm.driver == driver)
                .map(|(bot, _)| bot.clone())
                .collect();
            owned
                .into_iter()
                .filter_map(|bot| entries.remove(&bot))
                .collect()
        };
        let count = dropped.len();
        for warm in dropped {
            warm.close().await;
        }
        count
    }
}

/// The pool. Process-global (`shared`), because a turn is spawned as a task and nothing owns the
/// pool across turns; one instance per process is also what "one child per bot" means.
pub struct Pool {
    inner: Arc<Inner>,
}

impl Pool {
    pub fn with_idle(idle: Duration) -> Self {
        Self::with_limits(idle, DEFAULT_MAX_CHILDREN)
    }

    /// The pool with both knobs, for tests: an idle window and a cap on parked children.
    pub fn with_limits(idle: Duration, max: usize) -> Self {
        Self {
            inner: Arc::new(Inner {
                idle,
                max,
                entries: Mutex::new(HashMap::new()),
                sweeper: Mutex::new(false),
            }),
        }
    }

    /// The process-wide pool, configured from `DUNE_HARNESS_WARM_IDLE` and `DUNE_HARNESS_WARM_MAX`
    /// once.
    pub fn shared() -> &'static Pool {
        static POOL: std::sync::OnceLock<Pool> = std::sync::OnceLock::new();
        POOL.get_or_init(|| Pool::with_limits(idle_window(), max_children()))
    }

    /// Whether children are pooled at all. `DUNE_HARNESS_WARM_IDLE=0` turns the whole thing off,
    /// which is also how a test proves the cold path still works.
    #[cfg(test)]
    pub fn enabled(&self) -> bool {
        self.inner.enabled()
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.inner.len()
    }

    #[cfg(test)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Claim this bot's warm child, if there is a usable one.
    ///
    /// `None` means "spawn": either nothing was parked, the parked child speaks another driver, its
    /// pipe has closed, or its idle window is over. A rejected child is closed here, so it cannot be
    /// claimed twice and cannot outlive its window.
    pub fn take(&self, bot: &str, driver: &str) -> Option<Warm> {
        self.inner.take(bot, driver)
    }

    /// The session already open for this bot, when this bot is sitting in the pool. `None` means a
    /// pre-warm has something to do; `Some(id)` is the answer a repeat call gives back, so the
    /// second tap in a session names the session the first one opened instead of opening another.
    pub fn parked_session(&self, bot: &str, driver: &str) -> Option<String> {
        self.inner.peek_session(bot, driver)
    }

    /// Whether a warm child **and its live session** are parked for this bot.
    ///
    /// The roster's `live` flag: "the harness behind this bot is loaded", which is true across an
    /// idle gap and says nothing about whether a turn is in flight (that is `answering`).
    pub fn is_warm(&self, bot: &str) -> bool {
        self.inner.is_warm(bot)
    }

    /// The idle window this pool keeps a child for. The pre-warm throttle uses the same window, so
    /// "one pre-warm per bot per window" and "a parked child is kept this long" cannot drift apart.
    pub fn idle(&self) -> Duration {
        self.inner.idle
    }

    /// Park a child for the next turn. `false` means it was not kept — pooling is off, or the child
    /// is already dead — and the caller must close it.
    pub fn put(&self, warm: Warm) -> bool {
        let kept = self.inner.put(warm);
        if kept {
            self.ensure_sweeper();
        }
        kept
    }

    /// Close every parked child for one driver and answer how many went. See
    /// [`Inner::close_driver`]: an update calls this so the next turn spawns the binary that was just
    /// installed instead of a parked one from the previous version.
    pub async fn close_driver(&self, driver: &str) -> usize {
        self.inner.close_driver(driver).await
    }

    /// Start the sweeper, once. It runs for the life of the process and costs a map walk per tick.
    fn ensure_sweeper(&self) {
        let mut started = Inner::lock(self.inner.sweeper.lock());
        if *started {
            return;
        }
        *started = true;
        let inner = Arc::clone(&self.inner);
        tokio::spawn(async move {
            // A short window is swept often so a test — and a person — sees the child go; a long one
            // does not need to be walked more than once a second.
            let tick = inner.idle.min(Duration::from_secs(1)).max(Duration::from_millis(50));
            loop {
                tokio::time::sleep(tick).await;
                let closed = inner.sweep().await;
                if closed > 0 {
                    eprintln!(
                        "duned harness: closed {closed} warm child(ren) idle past {}s",
                        inner.idle.as_secs()
                    );
                }
            }
        });
    }
}

/// `DUNE_HARNESS_WARM_IDLE`, in seconds. Unset is [`DEFAULT_IDLE`]; `0` disables pooling.
///
/// Public because a pre-warm is throttled by the same number (`prewarm::retry_window`), so a
/// pre-warm that outlived the pool's own window cannot be the reason a bot that has nothing parked
/// is not warmed.
pub fn idle_window() -> Duration {
    std::env::var("DUNE_HARNESS_WARM_IDLE")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(DEFAULT_IDLE)
}

/// `DUNE_HARNESS_WARM_MAX` — how many children may be parked at once. Unset is
/// [`DEFAULT_MAX_CHILDREN`]; `0` means "no cap", so the idle window alone decides.
pub fn max_children() -> usize {
    std::env::var("DUNE_HARNESS_WARM_MAX")
        .ok()
        .and_then(|value| value.trim().parse::<usize>().ok())
        .unwrap_or(DEFAULT_MAX_CHILDREN)
}

#[cfg(test)]
mod tests {
    use super::super::mcp_host::{Grant, TokenStore};
    use super::*;
    use tokio::io::AsyncReadExt;

    /// One `AcpClient` over an in-memory duplex: a real client, no child process. The far end is
    /// returned so a test can keep the pipe open or drop it (which is how "the child died" is
    /// staged).
    fn acp_pair() -> (Arc<AcpClient>, tokio::io::DuplexStream) {
        let (ours, theirs) = tokio::io::duplex(4096);
        // `from_parts(writer, reader)`: the client writes to its stdin and reads its stdout.
        let (reader, writer) = tokio::io::split(ours);
        (Arc::new(AcpClient::from_parts(writer, reader)), theirs)
    }

    /// Drain the child's side so the writer's frames go somewhere and the pipe stays open.
    fn keep_open(theirs: tokio::io::DuplexStream) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            let mut theirs = theirs;
            let mut buf = vec![0u8; 1024];
            loop {
                match theirs.read(&mut buf).await {
                    Ok(0) | Err(_) => return,
                    Ok(_) => {}
                }
            }
        })
    }

    fn grant(bot: &str) -> Grant {
        Grant {
            bot_id: bot.into(),
            driver_id: "opencode".into(),
            model: None,
            workspace: std::path::PathBuf::from("/tmp"),
            harness_home: std::path::PathBuf::from("/tmp"),
            issued: Instant::now(),
            attachments: Vec::new(),
        }
    }

    #[tokio::test]
    async fn a_parked_child_is_handed_back_to_the_same_bot_and_its_driver() {
        let pool = Pool::with_idle(Duration::from_secs(30));
        let (client, theirs) = acp_pair();
        let _child = keep_open(theirs);
        assert!(pool.put(Warm::new("aria", "opencode", Arc::clone(&client), Default::default())));
        assert_eq!(pool.len(), 1);

        // Another bot's turn is never handed this child, and a refused take leaves it parked.
        assert!(pool.take("bruno", "opencode").is_none(), "not this bot's child");
        assert_eq!(pool.len(), 1);

        let warm = pool.take("aria", "opencode").expect("the parked child");
        assert!(Arc::ptr_eq(&warm.client, &client), "the same live process, not a new one");
        assert!(pool.is_empty(), "a take removes it: no two turns share one child");
    }

    #[tokio::test]
    async fn a_live_session_travels_with_the_child_and_names_its_conversation() {
        let pool = Pool::with_idle(Duration::from_secs(30));
        let (client, theirs) = acp_pair();
        let _child = keep_open(theirs);
        let host = Arc::new(McpHost::start().await.expect("loopback bind"));
        let token = host.store().issue_value(grant("aria"));
        pool.put(
            Warm::new("aria", "opencode", client, Default::default()).holding(SessionLink {
                host: Arc::clone(&host),
                token: token.clone(),
                session: "sess-live".into(),
                config_options: Vec::new(),
                conversation: "harness-aria".into(),
            }),
        );
        let warm = pool.take("aria", "opencode").expect("parked");
        let link = warm.link.as_ref().expect("the session came back with the child");
        assert_eq!(link.session, "sess-live");
        assert_eq!(link.conversation, "harness-aria");
        assert!(Arc::ptr_eq(&link.host, &host), "the host the session names is still serving");
        assert!(link.host.store().knows(&token), "and its bearer is still live");
        // Renewing the grant keeps the bearer: that is what lets a live session stay valid per turn.
        assert!(link.host.store().renew(&token, grant("aria")));
        assert!(link.host.store().knows(&token));
        assert!(!link.host.store().renew("never-issued", grant("aria")));
        drop(TokenStore::new());
    }

    #[tokio::test]
    async fn a_child_whose_pipe_closed_is_not_reused() {
        let pool = Pool::with_idle(Duration::from_secs(30));
        let (client, theirs) = acp_pair();
        let child = keep_open(theirs);
        pool.put(Warm::new("aria", "opencode", Arc::clone(&client), Default::default()));
        // The child dies between turns: EOF on the pipe, which is what `is_closed` reports.
        child.abort();
        let mut closed = false;
        for _ in 0..200 {
            if client.is_closed() {
                closed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(closed, "the reader noticed the closed pipe");
        assert!(pool.take("aria", "opencode").is_none(), "a dead child is respawned, not reused");
        assert!(pool.is_empty());
    }

    #[tokio::test]
    async fn an_entry_past_its_idle_window_is_closed_and_not_handed_out() {
        let pool = Pool::with_idle(Duration::from_millis(20));
        let (client, theirs) = acp_pair();
        let _child = keep_open(theirs);
        pool.put(Warm::new("aria", "opencode", Arc::clone(&client), Default::default()));
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(pool.take("aria", "opencode").is_none(), "the window is the promise");

        // The sweeper is the other half of that promise: it ends the child even if nobody asks.
        let (second, theirs2) = acp_pair();
        let _child2 = keep_open(theirs2);
        pool.put(Warm::new("bruno", "opencode", Arc::clone(&second), Default::default()));
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert!(pool.is_empty(), "the sweeper closed it without a request arriving");
    }

    #[tokio::test]
    async fn a_driver_that_changed_under_the_bot_gets_a_fresh_child() {
        let pool = Pool::with_idle(Duration::from_secs(30));
        let (client, theirs) = acp_pair();
        let _child = keep_open(theirs);
        pool.put(Warm::new("aria", "opencode", Arc::clone(&client), Default::default()));
        assert!(
            pool.take("aria", "codex").is_none(),
            "a binding edited between turns must not be answered by the old driver's process"
        );
    }

    #[tokio::test]
    async fn a_full_pool_evicts_the_child_parked_longest_ago() {
        // Three bots, room for two: the pool is for the bots somebody is talking to, and the one
        // that just spoke must never be the one closed to make room.
        let pool = Pool::with_limits(Duration::from_secs(30), 2);
        let (first, first_child) = acp_pair();
        let _keep_first = keep_open(first_child);
        assert!(pool.put(Warm::new("aria", "opencode", Arc::clone(&first), Default::default())));
        tokio::time::sleep(Duration::from_millis(20)).await;
        let (second, second_child) = acp_pair();
        let _keep_second = keep_open(second_child);
        assert!(pool.put(Warm::new("bruno", "opencode", Arc::clone(&second), Default::default())));
        assert_eq!(pool.len(), 2);

        tokio::time::sleep(Duration::from_millis(20)).await;
        let (third, third_child) = acp_pair();
        let _keep_third = keep_open(third_child);
        assert!(pool.put(Warm::new("cody", "opencode", Arc::clone(&third), Default::default())));
        assert_eq!(pool.len(), 2, "the cap holds");

        // `aria` was parked first, so `aria` is the one that went; the two most recent stay.
        assert!(pool.take("aria", "opencode").is_none(), "the oldest child was evicted");
        assert!(pool.take("bruno", "opencode").is_some());
        assert!(pool.take("cody", "opencode").is_some());
    }

    #[tokio::test]
    async fn parking_the_same_bot_again_replaces_its_entry_instead_of_counting_against_the_cap() {
        let pool = Pool::with_limits(Duration::from_secs(30), 1);
        let (first, first_child) = acp_pair();
        let _keep_first = keep_open(first_child);
        pool.put(Warm::new("aria", "opencode", Arc::clone(&first), Default::default()));
        let (second, second_child) = acp_pair();
        let _keep_second = keep_open(second_child);
        pool.put(Warm::new("aria", "opencode", Arc::clone(&second), Default::default()));
        assert_eq!(pool.len(), 1, "one bot, one child — a re-park is a replacement");
        let warm = pool.take("aria", "opencode").expect("the newer child");
        assert!(Arc::ptr_eq(&warm.client, &second));
    }

    #[test]
    fn the_default_window_covers_a_person_not_a_script() {
        // The measured failure this constant exists to prevent: at a 60 s window every turn in the
        // owner's log was `child=cold`, because people answer in minutes.
        assert!(
            DEFAULT_IDLE >= Duration::from_secs(300),
            "a warm child must outlive the pause between two messages of one conversation"
        );
        assert!(
            DEFAULT_MAX_CHILDREN >= 1,
            "the pool has to be able to hold at least the bot in use"
        );
    }

    #[tokio::test]
    async fn an_idle_window_of_zero_disables_pooling() {
        let pool = Pool::with_idle(Duration::ZERO);
        assert!(!pool.enabled());
        let (client, theirs) = acp_pair();
        let _child = keep_open(theirs);
        // `put` refuses, so the caller closes the child instead of parking it.
        assert!(!pool.put(Warm::new("aria", "opencode", client, Default::default())));
        assert!(pool.is_empty());
        assert!(pool.take("aria", "opencode").is_none());
    }
}
