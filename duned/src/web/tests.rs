//! Route tests for the web app: one per page, plus the refusals that make the pages safe.
//!
//! These run against a real listener on `127.0.0.1:0` and a real HTTP client, because the interesting
//! properties are the ones a handler can get right while the routing, the cookie and the middleware
//! stack get them wrong: that a page is reachable only with a session, that the cookie is `HttpOnly`,
//! that a form without the CSRF token changes nothing, and that no served byte names another host.

use super::*;
use crate::auth::Tickets;
use crate::pairing::Pairing;
use crate::store::Store;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const LOCAL: &str = "web-test-local-token-0123456789abcdef";

fn scratch(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("dune-web-{tag}-{}-{nanos}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch");
    dir
}

fn state(dir: &PathBuf) -> Arc<AppState> {
    Arc::new(AppState {
        store: Store::open(&dir.join("bridge.db")).expect("store"),
        pairing: Pairing::new(600.0),
        accounts: crate::accounts::Accounts::new(),
        tickets: Tickets::new(30.0, 300.0),
        limiter: crate::auth::RateLimiter::new(60, 60.0),
        salt: "salt-".repeat(8),
        public_host: "localhost".to_string(),
        data_home: dir.join("engine"),
        home: dir.clone(),
        attachments_dir: dir.join("attachments"),
        local_token: Arc::new(crate::local_token::LocalToken::from_value(
            LOCAL,
            dir.join("local.token"),
        )),
        local_computers: Default::default(),
        browsers: Default::default(),
        display_backend: crate::display_host::Backend::Host,
        // No desktop sidecar in this test's host: the routes answer 503 naming the
        // variable, which is exactly the standalone container's behaviour.
        desktop: None,
        reactions: crate::reactions::Registry::in_dir(dir),
        routines_host: crate::routines_host::RoutineStore::in_dir(dir),
        audit: Arc::new(crate::audit::AuditLog::in_dir(dir)),
    })
}

fn seed_bot(home: &FsPath, bot: &str, binding: &str) {
    let dir = home.join("bots").join(bot).join("harness");
    std::fs::create_dir_all(dir.join("workspace")).expect("bot dirs");
    std::fs::write(dir.join("binding.json"), binding).expect("binding");
}

/// One row of the transcript every client reads, written through the store's **one** message writer —
/// the same call `harness_turn::drive_turn` makes for a turn. A test that seeds through anything else
/// would be testing a transcript nobody has.
fn seed_row(app: &AppState, bot: &str, role: &str, text: &str) -> i64 {
    let conversation = app.store.conversation_ensure(bot);
    app.store.append_harness_message_to(bot, &conversation.id, &conversation.id, "seeded", role, text)
}

/// A browser: a cookie string and an HTTP client. Deliberately not a cookie jar — the test asserts
/// on the `Set-Cookie` header exactly as a browser would read it.
struct Browser {
    client: reqwest::Client,
    base: String,
    cookie: Option<String>,
}

impl Browser {
    fn new(base: String) -> Self {
        Self {
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .expect("client"),
            base,
            cookie: None,
        }
    }

    fn get(&self, path: &str) -> reqwest::RequestBuilder {
        let mut request = self.client.get(format!("{}{}", self.base, path));
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie.clone());
        }
        request
    }

    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        let mut request = self.client.post(format!("{}{}", self.base, path));
        if let Some(cookie) = &self.cookie {
            request = request.header("cookie", cookie.clone());
        }
        request
    }

    /// Sign in with the account this helper creates on first use, and keep the cookie. Returns the
    /// CSRF token the bot page carries.
    ///
    /// This is the only way in now: a username and a password against the same `users` row
    /// `duned user add` would have written. No pairing code, no device row.
    async fn sign_in(&mut self, app: &AppState) -> String {
        const PASSWORD: &str = "a-good-password";
        if app.store.count_users() == 0 {
            let hash = crate::accounts::hash_password(PASSWORD).expect("hash");
            assert!(app
                .store
                .create_user("user-1", "mo", &hash, &crate::accounts::params_label()));
        }
        let response = self
            .post("/app/login")
            .form(&[("username", "mo"), ("password", PASSWORD)])
            .send()
            .await
            .expect("login");
        assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "a password signs in");
        let set_cookie = response
            .headers()
            .get("set-cookie")
            .expect("a session cookie")
            .to_str()
            .expect("cookie text")
            .to_string();
        assert!(set_cookie.contains("HttpOnly"), "the session cookie must not be readable by script");
        assert!(set_cookie.contains("SameSite=Strict"), "the cookie must not ride a cross-site form");
        self.cookie = Some(set_cookie.split(';').next().unwrap().to_string());
        self.csrf_from("/app/bots").await
    }

    async fn csrf_from(&self, path: &str) -> String {
        let body = self.get(path).send().await.expect("page").text().await.expect("body");
        let marker = "name=\"_csrf\" value=\"";
        let start = body.find(marker).unwrap_or_else(|| panic!("no csrf field on {path}")) + marker.len();
        let rest = &body[start..];
        rest[..rest.find('"').expect("csrf end")].to_string()
    }
}

#[test]
fn a_cookie_is_secure_only_over_a_trusted_https_proxy() {
    let mut https = HeaderMap::new();
    https.insert("x-forwarded-proto", "https".parse().unwrap());
    assert!(secure_transport(true, &https));
    // The header alone is not configuration: a direct client can send it, and this process only
    // believes it when the deployment says a proxy exists.
    assert!(!secure_transport(false, &https));

    let mut http = HeaderMap::new();
    http.insert("x-forwarded-proto", "http".parse().unwrap());
    assert!(!secure_transport(true, &http));
    assert!(!secure_transport(true, &HeaderMap::new()), "no header is a loopback request");
}

#[test]
fn the_session_cookie_is_httponly_strict_and_secure_only_when_asked() {
    let plain = cookie_header("sid", false);
    assert!(plain.contains("; HttpOnly"));
    assert!(plain.contains("; SameSite=Strict"));
    assert!(!plain.contains("; Secure"));
    assert!(cookie_header("sid", true).ends_with("; Secure"));
}

/// A host with no user shows the setup wizard instead of the app, so a test that is about the
/// signed-out *app* has to have an account first. This is the smallest way to say "setup is done".
fn seed_user(app: &AppState) {
    if app.store.count_users() == 0 {
        let hash = crate::accounts::hash_password("a-good-password").expect("hash");
        assert!(app
            .store
            .create_user("user-1", "mo", &hash, &crate::accounts::params_label()));
    }
}

/// The password the wizard's tests type twice. The sign-in helper (`Browser::sign_in`) uses the same
/// one, so a host either way ends up with an account this file knows how to open.
const SETUP_PASSWORD: &str = "a-good-password";

/// A state directory and its `AppState`, before anything is served.
fn boot_dir(tag: &str) -> (PathBuf, Arc<AppState>) {
    let dir = scratch(tag);
    let app = state(&dir);
    std::fs::create_dir_all(app.data_home.join("profiles")).expect("engine home");
    (dir, app)
}

/// Serve a `Web` on an ephemeral port. Returns the base URL and the `Web` the routes are using.
async fn serve(web: Arc<Web>, dir: PathBuf) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let app = Arc::clone(&web.app);
    let router = router_with(Arc::clone(&web));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        axum::serve(listener, router.into_make_service_with_connect_info::<SocketAddr>())
            .await
            .expect("serve");
    });
    (Browser::new(format!("http://{addr}")), web, app, dir)
}

/// Boot the app. The host has no account yet: every page test signs in through `sign_in`, which
/// creates the owner the way `duned user add` would — and that is also what closes the wizard.
async fn boot(tag: &str) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let (dir, app) = boot_dir(tag);
    serve(Web::new(Arc::clone(&app), dir.clone()), dir).await
}

/// Boot a host with no account at all and leave it that way: every `/app` page is a redirect to
/// `/setup`.
async fn boot_fresh(tag: &str) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let (dir, app) = boot_dir(tag);
    serve(Web::new(Arc::clone(&app), dir.clone()), dir).await
}

/// The same, with a stated reading of the environment — the tailnet cases cannot be reached by
/// setting a process-wide variable in a test binary that runs in parallel.
async fn boot_fresh_with_tailnet(
    tag: &str,
    tailnet: crate::setup::Tailnet,
) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let (dir, app) = boot_dir(tag);
    serve(Web::new_with_tailnet(Arc::clone(&app), dir.clone(), tailnet), dir).await
}

/// Every tag carries each attribute once. Maud's conditional-class shorthand emits its own `class`
/// attribute, so `class="x" .y[cond]` renders `class="y" class="x"` — invalid HTML that a browser
/// halves silently and an eyeball misses. This catches that shape anywhere on a page.
fn no_duplicate_attributes(path: &str, body: &str) {
    for tag in body.split('<').skip(1) {
        let end = match tag.find('>') {
            Some(end) => end,
            None => continue,
        };
        let head = &tag[..end];
        for attribute in ["class=", "href=", "id=", "name=", "value="] {
            let count = head.matches(attribute).count();
            assert!(
                count <= 1,
                "{path}: <{head}> carries {attribute} {count} times"
            );
        }
    }
}

fn no_external_host(path: &str, body: &str) {
    for needle in ["http://", "https://", "//cdn", "src=\"//", "href=\"//"] {
        assert!(
            !body.contains(needle),
            "{path} references {needle:?} — the web app serves everything itself"
        );
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sign_in_behind_the_tailnet_proxy_mints_a_secure_cookie_and_loopback_does_not() {
    let tailnet = crate::setup::Tailnet {
        sidecar: true,
        authkey: false,
        dns_name: Some("dune.example.ts.net".to_string()),
    };
    let (browser, _web, app, _dir) = boot_fresh_with_tailnet("cookie-secure", tailnet).await;
    seed_user(&app);
    let form = [("username", "mo"), ("password", "a-good-password")];

    let proxied = browser
        .post("/app/login")
        .header("x-forwarded-proto", "https")
        .form(&form)
        .send()
        .await
        .expect("proxied login");
    assert_eq!(proxied.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = proxied
        .headers()
        .get("set-cookie")
        .expect("a session cookie")
        .to_str()
        .expect("cookie text");
    assert!(
        cookie.contains("; Secure"),
        "an HTTPS deployment must not mint a cookie a plaintext request can send: {cookie}"
    );

    // The same host on loopback has no proxy header: its cookie must still work over HTTP, or
    // signing in at 127.0.0.1 would redirect straight back to the login page.
    let direct = browser
        .post("/app/login")
        .form(&form)
        .send()
        .await
        .expect("loopback login");
    assert_eq!(direct.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = direct
        .headers()
        .get("set-cookie")
        .expect("a session cookie")
        .to_str()
        .expect("cookie text");
    assert!(!cookie.contains("; Secure"), "loopback HTTP keeps a usable cookie: {cookie}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn anonymous_page_requests_are_sent_to_the_login_and_nothing_else_is_served() {
    let (browser, _web, app, dir) = boot("anon").await;
    seed_user(&app);
    for path in [
        "/app",
        "/app/bots",
        "/app/bots/aria",
        "/app/cards",
        "/app/bots/aria/attachments",
        // The five BOTS settings pages: every one of them is behind the same gate as the rest.
        "/app/defaults",
        "/app/categories",
        "/app/routines",
        "/app/bots/aria/skills",
        "/app/bots/aria/mcp",
        "/app/bots/aria/routines",
    ] {
        let response = browser.get(path).send().await.expect("get");
        assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "{path}");
        assert!(
            response.headers()["location"].to_str().unwrap().starts_with("/app/login"),
            "{path} must redirect to the login, not render"
        );
        assert!(response.headers().get("set-cookie").is_none(), "{path} must not mint a session");
    }
    let root = browser.get("/").send().await.expect("root");
    assert_eq!(root.headers()["location"], "/app");
    // `/v1` is not part of this router: the web app is *merged* beside the API in `main`, never a
    // rewrite of it. `duned/tests/web.rs` asserts both halves answer on the one listener.
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_login_page_is_the_only_anonymous_page_and_it_reaches_no_other_host() {
    let (browser, _web, app, dir) = boot("login").await;
    seed_user(&app);
    let response = browser.get("/app/login").send().await.expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let csp = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("default-src 'none'"), "a page with no CSP is one script away from a CDN: {csp}");
    assert!(csp.contains("form-action 'self'"));
    let body = response.text().await.expect("body");
    // One way in: the account card, and the command that makes the first account.
    assert!(body.contains("name=\"username\""));
    assert!(body.contains("name=\"password\""));
    assert!(body.contains("duned user add &lt;name&gt;") || body.contains("duned user add <name>"));
    // No pairing surface: no code field, no device-id field, no "duned pair".
    assert!(!body.contains("Pairing code"), "{body}");
    assert!(!body.contains("duned pair"), "{body}");
    assert!(!body.contains("name=\"code\""), "{body}");
    assert!(!body.contains("name=\"device\""), "{body}");
    assert!(!body.contains("name=\"refresh\""), "{body}");
    no_external_host("/app/login", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// An old `/app?code=…` link is not redeemed: it lands on the sign-in page with the sentence that
/// says pairing was removed, and mints no cookie on the way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retired_code_link_lands_on_the_sign_in_page_with_the_sentence() {
    let (browser, _web, app, dir) = boot("retired-code").await;
    seed_user(&app);
    let response = browser.get("/app?code=123456").send().await.expect("app");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().unwrap().to_string();
    assert!(location.starts_with("/app/login?error="), "{location}");
    assert!(location.contains("Pairing%20was%20removed"), "{location}");
    assert!(response.headers().get("set-cookie").is_none(), "a retired link mints nothing");

    let page = browser.get("/app/login").send().await.expect("login").text().await.expect("body");
    assert!(page.contains("duned user add"), "the page names the first-user command");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_username_and_password_is_the_only_sign_in_and_writes_a_session_not_a_device() {
    let (mut browser, _web, app, dir) = boot("account-only").await;
    let csrf = browser.sign_in(&app).await;
    assert!(!csrf.is_empty());

    // The sign-in is a `sessions` row; nothing created a `devices` row.
    assert_eq!(app.store.list().len(), 0, "the only way in is an account, not a pairing");
    let sessions = app.store.list_sessions();
    assert_eq!(sessions.len(), 1);
    assert!(!sessions[0].paired);
    assert_eq!(sessions[0].label, "Web (browser)");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_retired_pairing_code_cannot_sign_in() {
    let (browser, _web, app, dir) = boot("badcode").await;
    seed_user(&app);
    let response = browser
        .post("/app/login")
        .form(&[("code", "123456")])
        .send()
        .await
        .expect("login");
    assert!(response.status() != reqwest::StatusCode::SEE_OTHER, "a code must mint nothing");
    assert!(response.headers().get("set-cookie").is_none());
    let body = response.text().await.expect("body");
    assert!(!body.contains("Pairing code"), "{body}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_page_renders_for_a_signed_in_browser_and_reaches_no_other_host() {
    let (mut browser, web, app, dir) = boot("pages").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode","model":"test/model"}"#);
    let csrf = browser.sign_in(&app).await;

    // A transcript and a shelf row, written through the store the pages read. The transcript is the
    // daemon's `harness_messages` — the same rows `GET /v1/bots/{bot}/messages` pages for the apps.
    seed_row(&app, "aria", "user", "hello there");
    seed_row(&app, "aria", "assistant", "hi. what do you need?");
    let shelf = web.shelf.add("aria", "note.txt", "text/plain", b"notes").expect("shelf");

    let bots = browser.get("/app/bots").send().await.expect("bots");
    assert_eq!(bots.status(), reqwest::StatusCode::OK);
    let bots_body = bots.text().await.expect("body");
    assert!(bots_body.contains("aria"), "the bot list names the bot");
    assert!(bots_body.contains("opencode"), "the bot list says which harness runs it");
    no_external_host("/app/bots", &bots_body);
    no_duplicate_attributes("/app/bots", &bots_body);

    let conversation = browser.get("/app/bots/aria").send().await.expect("conversation");
    assert_eq!(conversation.status(), reqwest::StatusCode::OK);
    let body = conversation.text().await.expect("body");
    assert!(body.contains("hello there"));
    assert!(body.contains("hi. what do you need?"));
    assert!(body.contains(&format!("value=\"{csrf}\"")) || body.contains("_csrf"), "forms carry the token");
    assert!(body.contains("name=\"text\""), "the composer is on the page");
    no_external_host("/app/bots/aria", &body);
    no_duplicate_attributes("/app/bots/aria", &body);

    let attachments = browser.get("/app/bots/aria/attachments").send().await.expect("attachments");
    assert_eq!(attachments.status(), reqwest::StatusCode::OK);
    let body = attachments.text().await.expect("body");
    assert!(body.contains("note.txt"));
    assert!(body.contains(&shelf.id));
    no_external_host("/app/bots/aria/attachments", &body);
    no_duplicate_attributes("/app/bots/aria/attachments", &body);

    let cards = browser.get("/app/cards").send().await.expect("cards");
    assert_eq!(cards.status(), reqwest::StatusCode::OK);
    let body = cards.text().await.expect("body");
    assert!(body.contains("Nothing is waiting"));
    no_external_host("/app/cards", &body);
    no_duplicate_attributes("/app/cards", &body);

    let download = browser
        .get(&format!("/app/bots/aria/attachments/{}", shelf.id))
        .send()
        .await
        .expect("download");
    assert_eq!(download.status(), reqwest::StatusCode::OK);
    assert_eq!(&download.bytes().await.expect("bytes")[..], b"notes");

    let css = browser.get("/app/assets/app.css").send().await.expect("css");
    assert_eq!(css.status(), reqwest::StatusCode::OK);
    assert_eq!(css.headers()["content-type"], "text/css; charset=utf-8");
    let js = browser.get("/app/assets/app.js").send().await.expect("js");
    assert_eq!(js.headers()["content-type"], "text/javascript; charset=utf-8");
    assert_eq!(
        browser.get("/app/assets/nope.txt").send().await.expect("missing").status(),
        reqwest::StatusCode::NOT_FOUND
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A stylesheet on the volume wins over the compiled one, says so, and is picked up by a page load
/// with no restart — and the reload route reports what it found, behind a credential.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_volume_stylesheet_wins_and_the_reload_route_confirms_it() {
    let (browser, _web, _app, dir) = boot("asset-overrides").await;

    // A host with no `web/` serves the compiled copy and gains no directory.
    let compiled = browser.get("/app/assets/app.css").send().await.expect("css");
    assert_eq!(compiled.status(), reqwest::StatusCode::OK);
    assert_eq!(compiled.headers()["x-dunebot-asset"], "compiled");
    assert!(!dir.join("web").exists(), "booting must not create the override directory");

    // The operator drops a replacement in. No restart, no reload call needed: the next request
    // stats the file, and a longer body is served whole.
    let override_body = "/* a fix */\n".to_string() + &"body{color:#fff}\n".repeat(4_000);
    std::fs::create_dir_all(dir.join("web")).expect("web");
    std::fs::write(dir.join("web").join("app.css"), &override_body).expect("override");
    let served = browser.get("/app/assets/app.css").send().await.expect("css");
    assert_eq!(served.headers()["x-dunebot-asset"], "volume");
    assert_eq!(served.headers()["cache-control"], "no-cache");
    assert!(served.headers().get("etag").is_some(), "an override carries a validator");
    // A host that put nothing there serves the compiled script unchanged.
    assert_eq!(
        browser.get("/app/assets/app.js").send().await.expect("js").headers()["x-dunebot-asset"],
        "compiled"
    );
    assert_eq!(served.text().await.expect("body"), override_body, "the whole file, not its head");

    // A request that a proxy forwarded is not loopback: without a bearer it is refused.
    let refused = browser
        .post("/v1/web/assets/reload")
        .header("x-forwarded-for", "203.0.113.9")
        .send()
        .await
        .expect("post");
    assert_eq!(refused.status(), reqwest::StatusCode::UNAUTHORIZED, "the route requires a credential");

    // With the host's own token it answers what is in force.
    let confirmed = browser
        .post("/v1/web/assets/reload")
        .header("x-forwarded-for", "203.0.113.9")
        .header(header::AUTHORIZATION.as_str(), format!("Bearer {LOCAL}"))
        .send()
        .await
        .expect("post");
    assert_eq!(confirmed.status(), reqwest::StatusCode::OK);
    let body: serde_json::Value = confirmed.json().await.expect("json");
    assert_eq!(body["reloaded"], json!(["app.css"]));
    assert_eq!(body["source"], "volume");

    // A deploy script on the host itself does not need the token, and a removal is seen at once.
    std::fs::remove_file(dir.join("web").join("app.css")).expect("remove");
    let local = browser.post("/v1/web/assets/reload").send().await.expect("post");
    assert_eq!(local.status(), reqwest::StatusCode::OK, "loopback is allowed");
    let body: serde_json::Value = local.json().await.expect("json");
    assert_eq!(body["reloaded"], json!([]));
    assert_eq!(body["source"], "compiled");
    assert_eq!(
        browser.get("/app/assets/app.css").send().await.expect("css").headers()["x-dunebot-asset"],
        "compiled"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The first page after signing in is the first bot's conversation, the way the Mac opens it — not
/// the create-a-bot form.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_first_page_after_signing_in_is_the_first_bot_s_conversation() {
    let (mut browser, _web, app, dir) = boot("landing-chat").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_row(&app, "aria", "assistant", "good morning");
    browser.sign_in(&app).await;

    let response = browser.get("/app").send().await.expect("app");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().expect("location").to_string();
    assert_eq!(location, "/app/bots/aria", "the landing page is the bot, not the form");

    // And the page it lands on is the conversation, with that bot's words on it.
    let page = browser
        .get(&location)
        .send()
        .await
        .expect("conversation")
        .text()
        .await
        .expect("body");
    assert!(page.contains("good morning"), "{page}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A host with no bots has nothing to open, so the first screen is still the page that makes one —
/// and the rail's own add control keeps that page one tap away.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_with_no_bots_lands_on_the_create_page() {
    let (mut browser, _web, app, dir) = boot("landing-empty").await;
    browser.sign_in(&app).await;

    let response = browser.get("/app").send().await.expect("app");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/app/bots");

    let page = browser.get("/app/bots").send().await.expect("bots").text().await.expect("body");
    assert!(page.contains("Create bot"), "the form is the page: {page}");
    assert!(
        page.contains("class=\"foot-btn add\" href=\"/app/bots\""),
        "the rail's + still opens the create page: {page}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The landing page is not merely the alphabetically first bot: it is the row the rail draws first,
/// pins and all. A pinned bot the rail lifts to the top is the one `/app` opens.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_landing_page_is_the_row_the_rail_draws_first() {
    let (mut browser, _web, app, dir) = boot("landing-order").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "cody", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    with_preference(&mut browser, "dunebot.pins=cody");

    let response = browser.get("/app").send().await.expect("app");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let location = response.headers()["location"].to_str().expect("location").to_string();
    assert_eq!(location, "/app/bots/cody", "the pinned bot is the rail's first row");

    // The rail on the page itself is the authority: read its first row and compare.
    let body = browser.get("/app/bots").send().await.expect("bots").text().await.expect("body");
    let rail = from(&body, "class=\"roster\"");
    let marker = "data-bot=\"";
    let at = rail.find(marker).expect("the rail draws a row") + marker.len();
    let drawn = &rail[at..at + rail[at..].find('"').expect("the row id ends")];
    assert_eq!(format!("/app/bots/{drawn}"), location, "the landing page is the rail's first row");
    std::fs::remove_dir_all(&dir).ok();
}

/// A first bot the host cannot open must not become the landing page: the roster is drawn instead,
/// carrying the host's own sentence, never a blank conversation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_first_bot_that_cannot_be_opened_lands_on_the_roster_with_the_hosts_sentence() {
    let (mut browser, _web, app, dir) = boot("landing-unreadable").await;
    // The rail's first row (it sorts before `aria`): a binding naming a harness this host does not
    // have, so the row is drawn but its conversation cannot be opened.
    seed_bot(&dir, "aaa-broken", r#"{"harness":"not-a-harness"}"#);
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let response = browser.get("/app").send().await.expect("app");
    assert_eq!(response.status(), reqwest::StatusCode::OK, "the roster, not a redirect");
    assert!(
        response.headers().get("location").is_none(),
        "nothing is sent to a conversation that cannot be read"
    );
    let body = response.text().await.expect("body");
    assert!(
        body.contains("<div class=\"notice bad\">") && body.contains("is not in the driver table"),
        "the host's own sentence is printed at the top: {body}"
    );
    assert!(body.contains("href=\"/app/bots/aaa-broken/delete\""), "the roster is drawn: {body}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_conversation_pages_backwards() {
    let (mut browser, _web, app, dir) = boot("pages-of-chat").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    for i in 1..=(store::PAGE + 12) {
        seed_row(&app, "aria", "user", &format!("message {i}"));
    }
    let newest = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(newest.contains(&format!("message {}", store::PAGE + 12)));
    assert!(!newest.contains(">message 1<"), "the oldest message is on the next page");
    assert!(newest.contains("Older messages"));
    let older = browser
        .get("/app/bots/aria?before=13")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert!(older.contains("message 12"));
    assert!(older.contains(">message 1<"));
    std::fs::remove_dir_all(&dir).ok();
}

/// The page draws the rows `GET /v1/bots/{bot}/messages` serves — the harness reader
/// (`Store::harness_page`), not a log of its own. The proof is a row written by the store's one message
/// writer, the same call a turn makes: it appears on the page with its own role and words, in the
/// reader's order, and the page names no conversation file.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_conversation_page_draws_the_rows_the_app_route_serves() {
    let (mut browser, _web, app, dir) = boot("one-history").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    seed_row(&app, "aria", "user", "from the phone");
    seed_row(&app, "aria", "assistant", "the answer the phone saw");

    let body = browser
        .get("/app/bots/aria")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");

    // The reader, and the page, hold the same rows in the same order — not "some rows".
    let rows = app.store.harness_page("aria", None, 50);
    assert_eq!(
        rows.iter().map(|row| row.content.as_str()).collect::<Vec<_>>(),
        ["from the phone", "the answer the phone saw"]
    );
    let mut seen = 0;
    for row in &rows {
        let found = body[seen..]
            .find(&row.content)
            .unwrap_or_else(|| panic!("the page is missing {:?}: {body}", row.content));
        seen += found;
    }
    assert!(body.contains("class=\"msg user\""), "the owner's row keeps its role: {body}");
    assert!(body.contains("class=\"msg assistant\""), "the answer's row keeps its role");
    assert!(
        !body.contains("web/conversations"),
        "the page must not name a conversation file of its own"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A conversation the browser had before Phase 0 is imported on the first page render, once, into the
/// transcript both screens read — and the file it came from is moved aside rather than deleted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_legacy_log_is_imported_once_and_then_shown_on_both_screens() {
    let (mut browser, _web, app, dir) = boot("legacy-import").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let legacy = store::Legacy::in_home(&dir);
    std::fs::create_dir_all(dir.join("web/conversations")).expect("dir");
    std::fs::write(
        legacy.path("aria"),
        "{\"seq\":1,\"role\":\"user\",\"text\":\"hello from the browser\",\"at\":1700000000.0}\n\
         {\"seq\":2,\"role\":\"assistant\",\"text\":\"an old answer\",\"at\":1700000001.0}\n",
    )
    .expect("legacy log");

    let first = browser
        .get("/app/bots/aria")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert!(first.contains("hello from the browser"), "the imported ask is on the page");
    assert!(first.contains("an old answer"), "so is the imported answer");

    // Imported, not read: the harness reader — the one `GET /v1/bots/{bot}/messages` calls — has them
    // now, with the roles they were written with.
    let rows = app.store.harness_page("aria", None, 50);
    assert_eq!(
        rows.iter().map(|row| (row.role.as_str(), row.content.as_str())).collect::<Vec<_>>(),
        [("user", "hello from the browser"), ("assistant", "an old answer")]
    );
    assert!(!legacy.path("aria").exists(), "the imported log is gone from its old name");
    assert!(legacy.imported_path("aria").is_file(), "…and kept, not deleted");

    // A re-run is not a second import: the transcript is still two rows, drawn once each.
    let second = browser
        .get("/app/bots/aria")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert_eq!(app.store.harness_page("aria", None, 50).len(), 2, "a re-run duplicated rows");
    // Once as the drawn paragraph, once in the row's `data-text` (Copy/Read's stored words) — the
    // drawn one is the `<p>` the renderer emits.
    assert_eq!(
        second.matches(">hello from the browser<").count(),
        1,
        "the imported message is drawn once"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_state_changing_form_refuses_a_missing_or_wrong_csrf_token() {
    let (mut browser, _web, app, dir) = boot("csrf").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let cases = [
        ("/app/bots/aria/send", vec![("text", "hello")]),
        ("/app/logout", vec![]),
        ("/app/cards/whatever/answer", vec![("field:password", "x")]),
        ("/app/cards/whatever/cancel", vec![]),
        ("/app/bots/aria/approvals/k", vec![("option", "once")]),
    ];
    for (path, fields) in cases {
        let response = browser.post(path).form(&fields).send().await.expect("post");
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN, "{path} without _csrf");
        let wrong = {
            let mut fields = fields.clone();
            fields.push(("_csrf", "not-the-token"));
            browser.post(path).form(&fields).send().await.expect("post")
        };
        assert_eq!(wrong.status(), reqwest::StatusCode::FORBIDDEN, "{path} with a wrong _csrf");
    }
    assert!(
        app.store.harness_page("aria", None, 50).is_empty(),
        "a refused form wrote nothing"
    );
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_is_listed_and_served_and_an_oversized_one_is_refused_by_its_own_sentence() {
    let (mut browser, _web, app, dir) = boot("upload").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let form = reqwest::multipart::Form::new()
        .text("_csrf", csrf.clone())
        .part(
            "file",
            reqwest::multipart::Part::bytes(b"hello, shelf".to_vec())
                .file_name("greeting.txt")
                .mime_str("text/plain")
                .expect("mime"),
        );
    let response = browser
        .post("/app/bots/aria/attachments")
        .multipart(form)
        .send()
        .await
        .expect("upload");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let page = browser
        .get("/app/bots/aria/attachments")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert!(page.contains("greeting.txt"));

    let no_csrf = reqwest::multipart::Form::new().part(
        "file",
        reqwest::multipart::Part::bytes(b"x".to_vec()).file_name("x.txt"),
    );
    let refused = browser
        .post("/app/bots/aria/attachments")
        .multipart(no_csrf)
        .send()
        .await
        .expect("upload");
    assert_eq!(refused.status(), reqwest::StatusCode::FORBIDDEN);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_credential_card_is_rendered_as_a_form_and_its_answer_changes_nothing_visible() {
    let (mut browser, _web, app, dir) = boot("cards").await;
    let csrf = browser.sign_in(&app).await;

    // The bot asks the way a bot does: the app-facing route, with the host's local token.
    let mut headers = HeaderMap::new();
    headers.insert(header::AUTHORIZATION, format!("Bearer {LOCAL}").parse().unwrap());
    let created = crate::credentials::create_card(
        State(Arc::clone(&app)),
        headers,
        axum::Json(serde_json::from_value(json!({
            "kind": "secret",
            "site": "github.com",
            "fields": ["password"],
            "note": "the deploy token",
            "asked_by": "aria",
            "store": true,
            "save_as": "github/deploy",
        }))
        .expect("card body")),
    )
    .await
    .expect("card");
    let card_id = created.0["id"].as_str().expect("id").to_string();

    let page = browser.get("/app/cards").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("github.com"));
    assert!(page.contains("the deploy token"));
    assert!(page.contains("type=\"password\""), "a masked field is drawn as a password input");
    assert!(page.contains(&format!("/app/cards/{card_id}/answer")));
    no_external_host("/app/cards", &page);

    let response = browser
        .post(&format!("/app/cards/{card_id}/answer"))
        .form(&[("_csrf", csrf.as_str()), ("field:password", "s3cret-value")])
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let after = browser.get("/app/cards").send().await.expect("page").text().await.expect("body");
    assert!(after.contains("Nothing is waiting"), "an answered card leaves the list");
    assert!(!after.contains("s3cret-value"), "the value is never echoed back to a page");

    // Store semantics: the value went to the vault under the label the card named.
    let stored = crate::secrets::get(&app, "github/deploy").expect("stored");
    assert_eq!(stored, "s3cret-value");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_clarify_card_answers_with_the_option_that_was_clicked() {
    let (mut browser, _web, app, dir) = boot("clarify").await;
    let csrf = browser.sign_in(&app).await;
    let mut headers = HeaderMap::new();
    headers.insert(header::AUTHORIZATION, format!("Bearer {LOCAL}").parse().unwrap());
    let created = crate::credentials::create_card(
        State(Arc::clone(&app)),
        headers,
        axum::Json(serde_json::from_value(json!({
            "kind": "clarify",
            "site": "Which branch?",
            "fields": ["choice"],
            "options": ["main", "release/1.2"],
            "asked_by": "aria",
        }))
        .expect("card body")),
    )
    .await
    .expect("card");
    let card_id = created.0["id"].as_str().expect("id").to_string();

    let page = browser.get("/app/cards").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("release/1.2"));
    let response = browser
        .post(&format!("/app/cards/{card_id}/answer"))
        .form(&[("_csrf", csrf.as_str()), ("choice", "release/1.2")])
        .send()
        .await
        .expect("answer");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);

    let consumed = crate::credentials::consume_card(
        State(Arc::clone(&app)),
        {
            let mut headers = HeaderMap::new();
            headers.insert(header::AUTHORIZATION, format!("Bearer {LOCAL}").parse().unwrap());
            headers
        },
        axum::extract::Path(card_id),
    )
    .await
    .expect("consume");
    assert_eq!(consumed.0["values"]["choice"], "release/1.2");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_approval_form_for_a_turn_that_is_not_running_is_a_404_not_a_dead_form() {
    let (mut browser, _web, app, dir) = boot("approval-404").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    let response = browser
        .get("/app/bots/aria/approvals/nope")
        .send()
        .await
        .expect("approval");
    assert_eq!(response.status(), reqwest::StatusCode::NOT_FOUND);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_next_that_leaves_the_app_is_not_followed_after_signing_in() {
    let (browser, _web, app, dir) = boot("next").await;
    let hash = crate::accounts::hash_password("a-good-password").expect("hash");
    assert!(app
        .store
        .create_user("user-1", "mo", &hash, &crate::accounts::params_label()));
    let response = browser
        .post("/app/login")
        .form(&[
            ("username", "mo"),
            ("password", "a-good-password"),
            ("next", "https://evil.example/"),
        ])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/app/bots");
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------------------------
// Layout: the shapes the owner asked for, pinned so a later change cannot quietly undo them.
// ---------------------------------------------------------------------------------------------

/// The anchor tag that owns `href="<path>"`, so a test can ask what classes it carries without
/// depending on attribute order.
fn anchor_for(path: &str, body: &str) -> String {
    let href = format!("href=\"{path}\"");
    let start = body.find(&href).unwrap_or_else(|| panic!("no link to {path} on the page"));
    let open = body[..start].rfind('<').expect("tag start");
    let close = start + body[start..].find('>').expect("tag end");
    body[open..close].to_string()
}

/// The composer parses as one row: the shelf control, the field and Send sit inside the same
/// `.composer-row` inside the form that posts the message, and nothing else is in it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_composer_is_one_row_and_the_shelf_control_lives_inside_it() {
    let (mut browser, web, app, dir) = boot("composer-row").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    web.shelf.add("aria", "note.txt", "text/plain", b"notes").expect("shelf");
    browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");

    let form_start = body.find("id=\"composer\"").expect("the composer form");
    let form_open = body[..form_start].rfind("<form").expect("form open");
    let form_close = form_start + body[form_start..].find("</form>").expect("the form closes");
    let form = &body[form_open..form_close];
    assert!(form.contains("action=\"/app/bots/aria/send\""), "the composer posts the message: {form}");
    assert!(form.contains("name=\"text\""), "the composer owns the field: {form}");
    // The control is a **label over a hidden file input**, so pressing it opens the system picker
    // instead of navigating to the attachments page; the input itself lives in its own form beside
    // the composer, because HTML forbids one form inside another.
    assert!(form.contains("Attach a file"), "the picker's control is inside the composer row: {form}");
    assert!(form.contains("class=\"attach\""), "the picker's control is a quiet control, not a header button");
    assert!(form.contains("for=\"attach-input\""), "the control points at the picker: {form}");
    assert!(!form.contains("href=\"/app/bots/aria/attachments\""), "the + must not navigate: {form}");
    assert!(body.contains("id=\"attach-input\""), "the page carries the file input");
    assert!(body.contains("id=\"attach-form\""), "and the form it belongs to");
    assert!(body.contains("enctype=\"multipart/form-data\""), "the upload posts a file, not a field");

    let row_start = form.find("class=\"composer-row\"").expect("one row");
    let row = &form[row_start..];
    let field = row.find("name=\"text\"").expect("the field is in the row");
    let attach = row.find("class=\"attach\"").expect("the shelf control is in the row");
    let send = row.find("class=\"send\"").expect("Send is in the row");
    assert!(attach < field && field < send, "shelf, field and Send are one row: {row}");

    // The header no longer carries a filled Attachments button: that was the thing being moved.
    let header = from(&body, "class=\"chat-head\"");
    let header = &header[..header.find("</header>").expect("header ends")];
    assert!(!header.contains("Attachments"), "Attachments left the chat header: {header}");
    std::fs::remove_dir_all(&dir).ok();
}

fn stub_catalogue(pin: &str) -> crate::model_catalogue::Catalogue {
    crate::model_catalogue::Catalogue {
        driver: "opencode".to_string(),
        source: crate::model_catalogue::Source::Builtin,
        models: vec![crate::model_catalogue::Model {
            provider: "opencode-go".to_string(),
            model: "deepseek-v4.1-flash".to_string(),
        }],
        default: Some(pin.to_string()),
        note: None,
        contexts: Default::default(),
    }
}

fn composer_row(catalogue: &crate::model_catalogue::Catalogue, current: Option<&str>,
                spent: &PageUsage) -> String {
    let session = Session { device: "test".to_string(), csrf: "token".to_string(), created: 0.0 };
    composer_markup(&session, "aria", false, &[], catalogue, current, spent).into_string()
}

/// The composer is the Mac's: **one row** carrying the attach control, the model pill, the field,
/// the gauge inside the composer and the send arrow — in that order, on one baseline — and the old
/// session line (an uppercase MODEL caption, a select and a `Use` button above the field) is gone.
#[test]
fn the_composer_row_is_attach_pill_field_gauge_and_send() {
    let catalogue = stub_catalogue("opencode-go/deepseek-v4.1-flash");
    let spent = PageUsage { used: 0, window: Some(1_048_576), total: 0, input: 0, output: 0 };
    let body = composer_row(&catalogue, Some("opencode-go/deepseek-v4.1-flash"), &spent);

    let row_start = body.find("class=\"composer-row\"").expect("one row");
    let row_end = row_start + body[row_start..].find("class=\"shelf\"").unwrap_or(body[row_start..].len());
    let row = &body[row_start..row_end];
    let attach = row.find("class=\"attach\"").expect("the attach control is on the row");
    let pill = row.find("class=\"model-pill\"").expect("the model pill is on the row");
    let field = row.find("name=\"text\"").expect("the field is on the row");
    let gauge = row.find("id=\"session-tokens\"").expect("the gauge is inside the composer");
    let send = row.find("class=\"send\"").expect("the send arrow is on the row");
    assert!(attach < pill && pill < field && field < gauge && gauge < send,
            "attach, pill, field, gauge, send — in that order: {row}");

    assert!(!body.contains("session-line"), "the old session line is gone: {body}");
    assert!(!body.contains("class=\"model-label\""), "no MODEL caption is left: {body}");
    assert!(!body.contains("<script"), "the composer carries no script of its own: {body}");
    assert!(!body.contains("<style"), "and no inline style: {body}");
}

/// The pill carries the current model — `provider/model`, the same string the Mac's
/// `SessionLine.model` prints — and the model form is still a plain post to the unchanged route.
/// The picker is one dense radio row per model, the current one checked, and `Use` is its one
/// submit — no `<select>`, no full-width slab.
#[test]
fn the_pill_carries_the_current_model_and_the_model_form_still_posts() {
    let catalogue = stub_catalogue("opencode-go/deepseek-v4.1-flash");
    let spent = PageUsage { used: 0, window: Some(1_048_576), total: 0, input: 0, output: 0 };
    let body = composer_row(&catalogue, Some("opencode-go/deepseek-v4.1-flash"), &spent);
    assert!(body.contains("class=\"model-name\">opencode-go/deepseek-v4.1-flash<"),
            "the pill names the pinned model: {body}");
    assert!(body.contains("data-model=\"opencode-go/deepseek-v4.1-flash\""),
            "and the markup says which model it is: {body}");

    // The route is the one that already existed, and it is a plain form post.
    assert!(body.contains("action=\"/app/bots/aria/model\""), "{body}");
    assert!(body.contains("class=\"model-option\""), "one row per model: {body}");
    assert!(body.contains("type=\"radio\" name=\"model\" value=\"opencode-go/deepseek-v4.1-flash\" form=\"model-form\""),
            "the radio is the control and it posts the model form: {body}");
    assert!(body.contains("checked"), "the current model's radio is checked: {body}");
    assert!(body.contains("class=\"model-option-note\""), "each row has its one-line note: {body}");
    assert!(!body.contains("<select"), "no listbox beside the rows: {body}");
    assert!(body.contains("type=\"submit\" form=\"model-form\" class=\"button small\""),
            "Use is a normal-size primary button: {body}");
    assert!(body.contains(">Use<"), "{body}");
    // Nothing on the page decides a model client-side.
    assert!(!body.contains("onchange="), "{body}");
    assert!(!body.contains("onclick="), "{body}");

    // A host that states no pin still carries the driver's name rather than an empty pill.
    let bare = composer_row(&stub_catalogue("opencode-go/deepseek-v4.1-flash"), None, &spent);
    assert!(bare.contains("class=\"model-name\">opencode-go/deepseek-v4.1-flash<"),
            "the driver's default names the pill when nothing is pinned: {bare}");
}

/// The search field is a help in a long catalogue and clutter in a short one: eight models is the
/// breakpoint, and the rows themselves are the list either way.
#[test]
fn the_model_search_appears_only_when_the_list_is_long() {
    let spent = PageUsage { used: 0, window: Some(1_048_576), total: 0, input: 0, output: 0 };
    let short = composer_row(&stub_catalogue("opencode-go/deepseek-v4.1-flash"),
                             Some("opencode-go/deepseek-v4.1-flash"), &spent);
    assert!(!short.contains("data-model-search"), "four models need no filter: {short}");

    let mut catalogue = stub_catalogue("opencode-go/deepseek-v4.1-flash");
    for n in 1..=8 {
        catalogue.models.push(crate::model_catalogue::Model {
            provider: "opencode-go".to_string(),
            model: format!("model-{n}"),
        });
    }
    let long = composer_row(&catalogue, Some("opencode-go/deepseek-v4.1-flash"), &spent);
    assert!(long.contains("data-model-search"), "nine models get a search field: {long}");
    assert!(long.contains("type=\"search\""), "{long}");
    assert_eq!(long.matches("class=\"model-option\"").count(), 9,
               "one dense row per model, no duplicates: {long}");
    assert_eq!(long.matches("type=\"radio\"").count(), 9, "one radio per row: {long}");
}

/// The counter inside the composer is `used/window` — the host's own numbers, `0/1M` before a turn
/// and `14k/1M` after — never the conversation's lifetime total and never a `+N` turn tail.
#[test]
fn the_counter_inside_the_composer_is_used_of_window() {
    let catalogue = stub_catalogue("opencode-go/deepseek-v4.1-flash");
    let empty = PageUsage { used: 0, window: Some(1_048_576), total: 0, input: 0, output: 0 };
    let body = composer_row(&catalogue, None, &empty);
    assert!(body.contains(">0/1M<"), "a fresh conversation reads 0/1M: {body}");

    let after = PageUsage { used: 14_000, window: Some(1_048_576), total: 2_000_000,
                            input: 12_000, output: 2_000 };
    let body = composer_row(&catalogue, None, &after);
    assert!(body.contains(">14k/1M<"), "the gauge is the newest turn's occupancy: {body}");
    assert!(!body.contains(" · +"), "no turn tail: {body}");
    assert!(!body.contains("2.0M Tokens"), "the lifetime total is the tooltip's, not the row's: {body}");
    assert!(body.contains("2M spent since it started"), "the total is still answered on hover: {body}");

    // No window from the driver is not a made-up `1M`: the count is printed alone.
    let unwindowed = PageUsage { used: 14_000, window: None, total: 14_000, input: 14_000, output: 0 };
    let body = composer_row(&catalogue, None, &unwindowed);
    assert!(body.contains(">14k<"), "no invented denominator: {body}");
    assert!(!body.contains("14k/1M"));
}

/// The answer is the page's own text — no bubble — and the owner's message is a bubble. Both carry
/// the same head line and an action row, and every verb in it is one this page really performs.
#[test]
fn an_assistant_row_is_full_width_and_the_owner_speaks_in_a_bubble() {
    let answer = message_markup("aria", "assistant", 1, "the answer", store::now(), &[], None, "csrf").into_string();
    assert!(answer.contains("class=\"msg assistant\""), "{answer}");
    assert!(answer.contains("class=\"body\""), "the answer is drawn as text: {answer}");
    assert!(!answer.contains("bubble"), "no bubble around the assistant's words: {answer}");
    assert!(answer.contains("class=\"actions\""), "each message has an action row: {answer}");
    assert!(answer.contains("data-action=\"copy\""), "copy is the one verb every page can do: {answer}");
    assert!(answer.contains("data-action=\"reply\""), "{answer}");
    assert!(answer.contains("data-action=\"speak\""), "read aloud is drawn (hidden until the API is there): {answer}");
    assert!(answer.contains("class=\"react\""), "the reaction picker is drawn: {answer}");
    for (emoji, _) in REACTIONS {
        assert!(answer.contains(emoji), "every offered reaction is in the picker: {emoji} {answer}");
    }

    let said = message_markup("aria", "user", 2, "hello", store::now(), &[], None, "csrf").into_string();
    assert!(said.contains("class=\"msg user\""), "{said}");
    assert!(said.contains("class=\"bubble\""), "the owner's words are a bubble: {said}");
    assert!(said.contains("class=\"actions\""), "{said}");
}

/// A body past the Mac's clamp is drawn as its preview plus "Show full message · N more lines", and
/// the full text stays in the markup behind the `<details>` — a drawing clamp, never a truncation.
#[test]
fn a_long_body_is_clamped_behind_the_macs_affordance() {
    let text: String = (1..=60).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    let body = message_markup("aria", "assistant", 3, &text, store::now(), &[], None, "csrf").into_string();
    assert!(body.contains("class=\"body preview\""), "the first fifty lines are the preview: {body}");
    assert!(body.contains("<details class=\"long\">"), "{body}");
    assert!(body.contains("Show full message · 10 more lines"), "{body}");
    assert!(body.contains("Show less"), "the open row says how to close: {body}");
    assert!(body.contains("line 60"), "the full body is kept: {body}");
    // The row's `data-text` carries the whole message for Copy/Read, so the drawn preview is the
    // region between its own class and the fold — not everything before `<details>`.
    let preview = &body[body.find("class=\"body preview\"").expect("the preview")
        ..body.find("<details").expect("the fold")];
    assert!(preview.contains("line 50"), "{preview}");
    assert!(!preview.contains("line 51"), "the preview stops at the fiftieth line: {preview}");

    // A short message has no fold at all.
    let short = message_markup("aria", "assistant", 4, "just one line", store::now(), &[], None, "csrf").into_string();
    assert!(!short.contains("Show full message"), "nothing to show in full: {short}");
    assert!(short.contains("class=\"body\"><p class=\"md-p\">just one line</p>"), "{short}");

    // …and the Mac's other two triggers: one enormous line, and a body dense with inline code.
    let wall = "x".repeat(4_001);
    assert!(message_markup("aria", "assistant", 5, &wall, store::now(), &[], None, "csrf")
        .into_string()
        .contains("Show full message"));
    let dense = (1..=41).map(|n| format!("`id_{n}` ")).collect::<String>();
    let body = message_markup("aria", "assistant", 6, &dense, store::now(), &[], None, "csrf").into_string();
    assert!(body.contains("Show full message"), "forty spans of inline code is a dump: {body}");
    assert!(body.contains("class=\"body preview\""), "{body}");
}

/// The transcript draws markdown, and it escapes before it structures: a `<script>` in a message is
/// text on the page, never an element.
#[test]
fn a_message_is_rendered_as_markdown_and_never_as_markup() {
    let body = message_markup(
        "aria",
        "assistant",
        9,
        "# Plan\n\n- `rsync` the vault\n\n<script>alert(1)</script> **bold**",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains("<h1 class=\"md-heading\">Plan</h1>"), "{body}");
    assert!(
        body.contains("<ul class=\"md-list\"><li><code>rsync</code> the vault</li></ul>"),
        "{body}"
    );
    assert!(!body.contains("<script>"), "a script tag must stay text: {body}");
    assert!(body.contains("&lt;script&gt;alert(1)&lt;/script&gt;"), "{body}");
    assert!(body.contains("<strong>bold</strong>"), "{body}");
    // The stored words travel with the row for Copy, Reply and Read, escaped as an attribute.
    assert!(body.contains("data-text=\"# Plan"), "{body}");
}

/// A clamped markdown body still folds: the preview is rendered markdown, so is the full body
/// behind the drawer, and the count is the Mac's own.
#[test]
fn the_clamp_renders_both_halves_and_the_drawer_still_works() {
    let text: String = (1..=60).map(|n| format!("- item {n}")).collect::<Vec<_>>().join("\n");
    let body =
        message_markup("aria", "assistant", 10, &text, store::now(), &[], None, "csrf").into_string();
    assert!(body.contains("class=\"body preview\""), "{body}");
    assert!(body.contains("Show full message · 10 more lines"), "{body}");
    assert!(body.contains("<details class=\"long\">"), "{body}");
    assert!(body.contains("<li>item 50</li>"), "the preview is rendered markdown: {body}");
    assert!(body.contains("<li>item 60</li>"), "the full body is rendered markdown: {body}");
    let preview = &body[body.find("class=\"body preview\"").expect("the preview")
        ..body.find("<details").expect("the fold")];
    assert!(!preview.contains("item 51"), "the preview stops at the fiftieth line: {preview}");
}

/// A reaction the host holds is drawn under the words, and pressing it posts the empty emoji that
/// clears it. The picker offers exactly the six both apps offer — nothing the registry refuses.
#[test]
fn a_reaction_is_drawn_and_removable_and_the_picker_offers_the_six() {
    let body = message_markup("aria", "assistant", 11, "hello", store::now(), &[], Some("👍"), "csrf")
        .into_string();
    assert!(body.contains("class=\"reaction\""), "{body}");
    assert!(body.contains("title=\"Remove your Thumbs Up reaction\""), "{body}");
    assert!(body.contains("name=\"emoji\" value=\"\""), "the chip's form clears it: {body}");
    assert!(body.contains("action=\"/app/bots/aria/react\""), "{body}");
    assert!(body.contains("data-selected"), "the chosen emoji is ringed in the picker: {body}");
    for (emoji, name) in REACTIONS {
        assert!(emoji.len() <= 8, "{name} is longer than the registry's emoji cap");
    }
}

/// The host's own categories, read on every render: the headings are the owner's groups in the
/// owner's order, each with the count the apps show, and a bot moved in another app is moved here on
/// the next page load — no rebuild, no cache, no client-side guess.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_sidebar_groups_bots_by_the_hosts_own_categories() {
    let (mut browser, _web, app, dir) = boot("roster-groups").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "cody", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "sol", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    // The file the Mac and the phone read: `$DUNE_HOME/categories.json`.
    write_categories(&dir, r#"{"categories":[{"name":"lab","order":1},{"name":"work","order":0}],
                               "bots":{"aria":"work","cody":"lab"}}"#);

    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    let order = group_headings(&body);
    assert_eq!(order, ["WORK", "LAB", "UNCATEGORIZED"],
               "the owner's arrangement, Uncategorized last: {order:?}");
    assert_eq!(group_count(&body, "WORK"), 1, "the heading counts its own rows");
    assert_eq!(group_count(&body, "LAB"), 1);
    assert_eq!(group_count(&body, "UNCATEGORIZED"), 1, "sol has no group and is drawn, not hidden");
    assert!(body.contains(r#"data-category="work""#), "a row says which group it is in");

    // …and the same bot, moved by an app, is moved here on the next request.
    write_categories(&dir, r#"{"categories":[{"name":"lab","order":1},{"name":"work","order":0}],
                               "bots":{"aria":"lab","cody":"lab"}}"#);
    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    assert_eq!(group_count(&body, "LAB"), 2, "the move is read per request, not baked in");
    assert_eq!(group_count(&body, "WORK"), 0);
    std::fs::remove_dir_all(&dir).ok();
}

/// A host that has never made a group is one heading, and the page says so in the markup: one group
/// over every bot means "unfiled", not "one category".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_host_with_no_categories_is_one_group_and_says_so() {
    let (mut browser, _web, app, dir) = boot("roster-fallback").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "cody", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    assert_eq!(group_headings(&body), ["ALL BOTS"]);
    assert_eq!(group_count(&body, "ALL BOTS"), 2);
    assert!(body.contains(r#"data-note="no-categories""#), "the fallback admits itself: {body}");
    assert!(body.contains("no categories yet"), "one sentence, in the markup");
    assert!(body.contains(r#"data-source="none""#), "the page says where the headings came from");
    std::fs::remove_dir_all(&dir).ok();
}

/// A row is a face, a name, one line of what the bot last said and when — the Mac's row, not a
/// text-only list with a bullet.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_sidebar_row_carries_the_face_the_name_the_preview_and_the_time() {
    let (mut browser, _web, app, dir) = boot("roster-row").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    seed_row(&app, "aria", "user", "hello there");
    seed_row(&app, "aria", "assistant", "the vault key is\nrotated every quarter");

    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    let row = from(&body, "class=\"row");
    let row = &row[..row.find("</a>").expect("the row closes")];

    assert!(row.contains(r#"data-bot="aria""#), "the row names its bot: {row}");
    assert!(row.contains("class=\"face\""), "the row carries a face: {row}");
    assert!(row.contains("<svg"), "the face is drawn, not a blank tile: {row}");
    assert!(row.contains("class=\"row-name\""), "the row carries a name");
    assert!(row.contains("the vault key is rotated every quarter"),
            "the second line is the last thing said, on one line: {row}");
    assert!(!row.contains("rotated every quarter\nthe"), "the preview is one line");
    assert!(row.contains("class=\"row-time\""), "the row carries a stamp");
    let stamp = from(row, "class=\"row-time\"");
    let stamp = &stamp[..stamp.find("</time>").expect("time closes")];
    assert!(stamp.contains("data-at=\""), "the stamp carries the stored epoch: {stamp}");
    assert!(stamp.contains("data-rel=\"1\""), "and asks the script for a clock reading: {stamp}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The floor is the Mac's three controls, and all three are real: settings reaches its page, search
/// reaches the host's message store, and the sidebar toggle folds this browser's rail.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_floor_is_the_macs_three_controls() {
    let (mut browser, _web, app, dir) = boot("rail-foot").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    let foot = from(&body, "class=\"railfoot\"");
    let foot = &foot[..foot.find("</aside>").expect("the rail ends")];
    assert_eq!(foot.matches("class=\"foot-btn").count(), 3, "three controls: {foot}");
    assert!(foot.contains(r#"href="/app/settings""#), "settings is a real destination");
    assert!(foot.contains(r#"href="/app/search""#), "search is a real destination: {foot}");
    assert!(foot.contains(r#"action="/app/rail""#), "the fold is a real form: {foot}");
    assert!(foot.contains(r#"aria-expanded="true""#), "an open rail says so: {foot}");
    assert_eq!(foot.matches("disabled").count(), 0, "nothing on the floor is drawn dead: {foot}");

    // The old row of links is gone; nothing it reached is.
    assert!(!body.contains("class=\"tabs\""), "the tabs row is not the floor any more");
    for href in ["/app/cards", "/app/providers", "/app/bots"] {
        assert!(body.contains(&format!("href=\"{href}\"")), "{href} is still one click away");
    }
    // Signing out moved to Settings, where a session's end belongs.
    let settings = browser.get("/app/settings").send().await.expect("settings");
    assert_eq!(settings.status(), reqwest::StatusCode::OK);
    let settings = settings.text().await.expect("body");
    assert!(settings.contains(r#"action="/app/logout""#), "the sign-out form is on Settings");
    std::fs::remove_dir_all(&dir).ok();
}

/// The conversation's header is the Mac's bot pill — a face and a name in a capsule — not a bare
/// title with the harness beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_chat_header_is_the_bot_pill() {
    let (mut browser, _web, app, dir) = boot("bot-pill").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    let head = from(&body, "class=\"chat-head\"");
    let head = &head[..head.find("</header>").expect("the header ends")];
    assert!(head.contains("class=\"bot-pill\""), "{head}");
    assert!(head.contains("class=\"face\""), "the pill carries the bot's face: {head}");
    assert!(head.contains("<svg"), "the face is drawn: {head}");
    assert!(head.contains("class=\"name\""), "and its name");
    assert!(head.contains("data-harness=\"opencode\""), "the harness is a fact on the pill, not a chip");
    assert!(!head.contains("class=\"pill\""), "the separate harness chip is gone: {head}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A signed-in browser carrying one extra preference cookie, the way a second request from the same
/// device would.
fn with_preference(browser: &mut Browser, cookie: &str) {
    let base = browser.cookie.clone().expect("signed in first");
    browser.cookie = Some(format!("{base}; {cookie}"));
}

/// The bot pill is the Mac's panel door: a link to a page that draws the Mac panel's rows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bot_pill_opens_a_panel_with_the_macs_rows() {
    let (mut browser, _web, app, dir) = boot("bot-panel").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode","model":"gpt-5"}"#);
    browser.sign_in(&app).await;

    let chat = browser.get("/app/bots/aria").send().await.expect("chat").text().await.expect("body");
    let head = from(&chat, "class=\"chat-head\"");
    let head = &head[..head.find("</header>").expect("the header ends")];
    assert!(head.contains(r#"href="/app/bots/aria/panel""#), "the pill is the panel door: {head}");

    let body = browser
        .get("/app/bots/aria/panel")
        .send()
        .await
        .expect("panel")
        .text()
        .await
        .expect("body");
    for label in panel::ROWS {
        assert!(body.contains(&format!(">{label}<")), "the panel has no `{label}` row: {body}");
    }
    // The rows that write do so through a form aimed at the host's own handler.
    for action in [
        "/app/bots/aria/panel/persona",
        "/app/bots/aria/panel/notes",
        "/app/bots/aria/panel/category",
    ] {
        assert!(body.contains(&format!("action=\"{action}\"")), "no form for {action}");
    }
    assert!(body.contains(r#"href="/app/bots/aria/delete""#), "delete keeps its confirm page");
    // Computer and Library are real pages now, so their rows are links to them rather than the
    // dead "Native only" badge they used to be. (`read_only` still draws the rows that have no
    // browser path — a bot with no memory documents gets one.)
    for page in ["computer", "library"] {
        assert!(
            body.contains(&format!("href=\"/app/bots/aria/{page}\"")),
            "the panel's `{page}` row is not a link to the page: {body}"
        );
    }
    assert!(body.contains(r#"name="_csrf""#), "every write carries the session's token");
    std::fs::remove_dir_all(&dir).ok();
}

/// Each panel row writes through the host's own route: the file the apps read is the file that changes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_panel_row_writes_through_the_hosts_own_route() {
    let (mut browser, _web, app, dir) = boot("panel-writes").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    // A memory document, a skill and an MCP server, in the places the host's handlers read.
    let profile = dir.join("bots").join("aria");
    let memories = profile.join("memories");
    std::fs::create_dir_all(&memories).expect("profile");
    std::fs::write(memories.join("MEMORY.md"), "old memory").expect("memory");
    std::fs::write(memories.join("USER.md"), "the owner").expect("user memory");
    let harness = dir.join("bots").join("aria").join("harness");
    let skill = harness.join(".claude").join("skills").join("polite");
    std::fs::create_dir_all(&skill).expect("skill dir");
    std::fs::write(skill.join("SKILL.md"), "---\ndescription: Be polite\n---\n").expect("skill");
    std::fs::write(
        harness.join("mcp-servers.json"),
        r#"{"servers":[{"name":"github","transport":"stdio","enabled":true}]}"#,
    )
    .expect("mcp");
    std::fs::write(dir.join("categories.json"), "{}").expect("categories");

    browser.sign_in(&app).await;
    let csrf = browser.csrf_from("/app/bots/aria/panel").await;

    let response = browser
        .post("/app/bots/aria/panel/persona")
        .form(&[("_csrf", csrf.as_str()), ("text", "You are Nova. Be brief.")])
        .send()
        .await
        .expect("persona");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let binding = std::fs::read_to_string(harness.join("binding.json")).expect("binding");
    assert!(binding.contains("Nova"), "the persona reached the binding: {binding}");

    let response = browser
        .post("/app/bots/aria/panel/notes")
        .form(&[("_csrf", csrf.as_str()), ("text", "Ship the panel")])
        .send()
        .await
        .expect("notes");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let notes = std::fs::read_to_string(profile.join("NOTES.md")).expect("notes file");
    assert_eq!(notes, "Ship the panel");

    let response = browser
        .post("/app/bots/aria/panel/memory/MEMORY.md")
        .form(&[("_csrf", csrf.as_str()), ("text", "new memory")])
        .send()
        .await
        .expect("memory");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(std::fs::read_to_string(memories.join("MEMORY.md")).unwrap(), "new memory");

    let response = browser
        .post("/app/bots/aria/panel/skills/polite")
        .form(&[("_csrf", csrf.as_str()), ("enabled", "false")])
        .send()
        .await
        .expect("skill");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert!(skill.join("SKILL.md.disabled").is_file(), "the skill was switched off by rename");

    let response = browser
        .post("/app/bots/aria/panel/mcp/github")
        .form(&[("_csrf", csrf.as_str()), ("enabled", "false")])
        .send()
        .await
        .expect("mcp");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let servers = std::fs::read_to_string(harness.join("mcp-servers.json")).expect("mcp file");
    assert!(servers.contains("\"enabled\":false"), "the server is off on disk: {servers}");

    let response = browser
        .post("/app/bots/aria/panel/category")
        .form(&[("_csrf", csrf.as_str()), ("category", "work")])
        .send()
        .await
        .expect("category");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);

    // A write without the session's token changes nothing.
    let before = std::fs::read_to_string(memories.join("MEMORY.md")).unwrap();
    let response = browser
        .post("/app/bots/aria/panel/memory/MEMORY.md")
        .form(&[("_csrf", "wrong"), ("text", "forged")])
        .send()
        .await
        .expect("forged");
    assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN);
    assert_eq!(std::fs::read_to_string(memories.join("MEMORY.md")).unwrap(), before);
    std::fs::remove_dir_all(&dir).ok();
}

/// Search reads the host's own message store, groups by bot, and starts from the matched line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_reads_every_bots_conversation_and_says_what_it_found() {
    let (mut browser, _web, app, dir) = boot("web-search").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "cody", r#"{"harness":"opencode"}"#);
    seed_row(&app, "aria", "assistant", "the vault key is rotated every quarter");
    seed_row(&app, "cody", "user", "where is the vault key written down");
    seed_row(&app, "cody", "assistant", "nothing about that here");
    browser.sign_in(&app).await;

    let body = browser.get("/app/search?q=vault").send().await.expect("search").text().await.expect("body");
    assert!(body.contains("<mark>vault</mark>"), "the matched word is drawn: {body}");
    assert!(body.contains("data-bot=\"aria\"") && body.contains("data-bot=\"cody\""), "grouped by bot: {body}");
    assert!(body.contains(r#"href="/app/bots/aria""#), "a hit links into the conversation: {body}");
    assert!(body.contains("2 messages in 2 bots"), "the count is the page's own: {body}");

    let empty = browser.get("/app/search").send().await.expect("empty").text().await.expect("body");
    assert!(empty.contains(r#"data-state="empty""#), "an empty query explains itself: {empty}");
    let short = browser.get("/app/search?q=v").send().await.expect("short").text().await.expect("body");
    assert!(short.contains(r#"data-state="short""#), "one character is not a search: {short}");
    let none = browser
        .get("/app/search?q=zzzz-not-there")
        .send()
        .await
        .expect("none")
        .text()
        .await
        .expect("body");
    assert!(none.contains(r#"data-state="no-results""#), "no matches says so: {none}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Folding is device-local, persisted in a cookie, and the folded markup is faces only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_rail_folds_to_faces_and_the_cookie_remembers_it() {
    let (mut browser, _web, app, dir) = boot("rail-fold").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    with_preference(&mut browser, "dunebot.rail=collapsed");

    let body = browser.get("/app/bots/aria").send().await.expect("folded").text().await.expect("body");
    assert!(body.contains(r#"data-rail="folded""#), "the shell gives the room back: {body}");
    assert!(body.contains(r#"class="rail is-folded""#), "the rail is folded: {body}");
    assert!(body.contains(r#"aria-expanded="false""#), "the toggle says it is folded: {body}");
    assert!(body.contains("Expand the bot list"), "and its title is honest: {body}");
    assert!(body.contains(r#"class="face""#), "faces are drawn");
    assert!(!body.contains("class=\"row-name\""), "no name text in the folded rail: {body}");
    assert!(!body.contains("class=\"group-head\""), "no headings in the folded rail: {body}");

    // The toggle writes the cookie, so the next request (a different browser state) is folded.
    let csrf = browser.csrf_from("/app/bots/aria").await;
    let response = browser
        .post("/app/rail")
        .form(&[("_csrf", csrf.as_str()), ("next", "/app/bots/aria"), ("fold", "collapsed")])
        .send()
        .await
        .expect("fold");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = response.headers().get("set-cookie").expect("a cookie").to_str().unwrap();
    assert!(cookie.contains("dunebot.rail=collapsed"), "{cookie}");
    assert!(cookie.contains("HttpOnly"), "the fold is not a script's to read: {cookie}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The toggle's own form must carry the value the route reads.
///
/// `POST /app/rail` compares `fold` against `rail::COLLAPSED` ("collapsed"). The form sent the word
/// "folded" instead, so every press wrote `open` and the rail never folded — and the test above missed
/// it because it posted the right value itself. This reads the value out of the page a browser gets.
#[tokio::test]
async fn the_toggle_form_sends_the_value_the_route_reads() {
    let (mut browser, _web, app, dir) = boot("rail-form-value").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("open").text().await.expect("body");
    assert!(body.contains(r#"data-rail="open""#), "the rail starts open: {body}");
    let marker = r#"name="fold" value=""#;
    let at = body.find(marker).unwrap_or_else(|| panic!("no fold field on the page: {body}"));
    let rest = &body[at + marker.len()..];
    let value = &rest[..rest.find('"').expect("a closing quote")];
    assert_eq!(
        value,
        crate::web::rail::COLLAPSED,
        "the open rail's toggle must ask for the folded value the route compares against"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Pinned bots are a heading above the categories, and the pin is a cookie the rail's control writes.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pinned_bots_come_first_and_the_pin_is_this_browsers() {
    let (mut browser, _web, app, dir) = boot("rail-pins").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "cody", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    with_preference(&mut browser, "dunebot.pins=cody");

    let body = browser.get("/app/bots").send().await.expect("bots").text().await.expect("body");
    let pinned = body.find(r#"data-category="Pinned""#).expect("a Pinned heading");
    let other = body.find(r#"data-category="Host""#).expect("the host heading");
    assert!(pinned < other, "Pinned is above every category: {body}");
    assert!(body.contains(r#"data-pinned="true""#), "the row says it is pinned: {body}");
    let cody = from(&body, "data-bot=\"cody\"");
    assert!(cody.contains("Unpin cody"), "the affordance is the unpin press: {cody}");
    let aria = from(&body, "data-bot=\"aria\"");
    assert!(aria.contains("Pin aria to top"), "an unpinned row offers the pin: {aria}");

    let csrf = browser.csrf_from("/app/bots").await;
    let response = browser
        .post("/app/pins")
        .form(&[("_csrf", csrf.as_str()), ("bot", "aria"), ("pin", "on"), ("next", "/app/bots")])
        .send()
        .await
        .expect("pin");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = response.headers().get("set-cookie").expect("a cookie").to_str().unwrap();
    assert!(cookie.contains("dunebot.pins="), "{cookie}");
    assert!(cookie.contains("aria"), "the pressed bot joined the pins: {cookie}");
    assert!(cookie.contains("cody"), "and the old pin was kept: {cookie}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The page from the first `needle` on — the rail, one row, one header. A missing needle is the
/// failure, with the needle in the sentence.
fn from(body: &str, needle: &str) -> String {
    let at = body.find(needle).unwrap_or_else(|| panic!("the page has no {needle}"));
    body[at..].to_string()
}

/// The headings, in the order the page draws them.
/// The categories' headings, in the order the page draws them. The rail's own **Host** heading is
/// not one of the owner's categories, so it is not counted among them.
fn group_headings(body: &str) -> Vec<String> {
    let mut names = Vec::new();
    for section in body.split("<section").skip(1) {
        if section.starts_with(" class=\"group group-") {
            // The rail's own utility sections (the Host card, the Group chats list) are not the
            // owner's bot groups: they carry their own heading and must not be counted here.
            continue;
        }
        let Some(at) = section.find("class=\"group-name\"") else { continue };
        let rest = &section[at..];
        let open = rest.find('>').expect("the name opens") + 1;
        let close = rest[open..].find('<').expect("the name closes");
        names.push(rest[open..open + close].to_string());
    }
    names
}

/// The count the heading prints.
fn group_count(body: &str, heading: &str) -> usize {
    let at = body.find(&format!(">{heading}</span>")).unwrap_or_else(|| panic!("no {heading} heading"));
    let rest = &body[at..];
    let count = rest.find("class=\"group-count\"").expect("a count");
    let text = &rest[count..];
    let open = text.find('>').expect("the count opens") + 1;
    let close = text[open..].find('<').expect("the count closes");
    text[open..open + close].trim().parse().unwrap_or_else(|_| panic!("{heading} has no number"))
}

/// The owner's categories file, as `categories.rs` stores it.
fn write_categories(home: &FsPath, document: &str) {
    let compact: String = document.split_whitespace().collect::<Vec<_>>().join(" ");
    std::fs::write(home.join(crate::categories::FILE), compact).expect("categories.json");
}

/// A row with role `error` is drawn as a failure row with its detail folded away, never as a message.
///
/// The id is a legacy one: an imported log may carry a failed turn from before Phase 0, and it must
/// still read as a failure. The turn path itself writes no `error` row — a failure is the `error`
/// event, and the transcript holds the words that were said.
#[test]
fn a_failed_turn_is_a_failure_row_and_not_a_bubble() {
    let body = message_markup("aria", "error", 7, "the harness exited with status 3", store::now(), &[], None, "csrf")
        .into_string();
    assert!(body.contains("class=\"failure\""), "an error gets its own class: {body}");
    assert!(body.contains("role=\"alert\""), "a failure announces itself");
    assert!(body.contains("Turn failed"), "the row says what happened");
    assert!(body.contains("<details"), "the reason is behind a fold");
    assert!(body.contains("<summary>details</summary>"));
    assert!(body.contains("the harness exited with status 3"), "the detail is kept, just folded");
    assert!(!body.contains("class=\"msg error\""), "a failure must not be styled as a message");
}

/// Every timestamp carries the stored value, so the browser can show local time and nothing the
/// host recorded is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_timestamp_carries_its_stored_value_for_the_browser_to_localise() {
    let (mut browser, web, app, dir) = boot("stamps").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    seed_row(&app, "aria", "user", "hello there");
    web.shelf.add("aria", "note.txt", "text/plain", b"notes").expect("shelf");

    // The stamp the page prints is the row's own: read the row back the way the page does.
    let row = app.store.harness_page("aria", None, 1).remove(0);
    let epoch = row.timestamp.floor() as i64;
    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("<time class=\"stamp\""), "a stamp is a machine-readable time element");
    assert!(body.contains(&format!("data-at=\"{epoch}\"")), "the stored epoch is on the element");
    assert!(body.contains("datetime=\""), "ISO 8601 is there for a machine");
    assert!(body.contains(" UTC</time>"), "before script runs the text is honest about its zone");

    // The page's own script is what turns that into the reader's clock: no inline script, because
    // the CSP is `script-src 'self'`.
    assert!(assets::JS.contains("time[data-at]"), "the script finds the stamps");
    assert!(assets::JS.contains("toLocaleString"), "the script renders them in the local zone");
    assert!(assets::JS.contains("chat-body"), "the script scrolls the transcript, not the page");

    // The attachment table carries the same shape.
    let shelf_page = browser
        .get("/app/bots/aria/attachments")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert!(shelf_page.contains("<time class=\"stamp\""), "the shelf stamps localise too");
    std::fs::remove_dir_all(&dir).ok();
}


/// The page offers the account, and a sign-in through it is a real session row: it shows in the
/// device list, and revoking it from there logs the browser out on its next request. It is the only
/// form on the page — pairing was removed, not kept beside it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_password_sign_in_on_the_page_is_a_session_that_can_be_revoked() {
    let (mut browser, _web, app, dir) = boot("account-page").await;

    seed_user(&app);
    let body = browser.get("/app/login").send().await.expect("page").text().await.expect("body");
    assert!(body.contains(r#"name="username""#), "the page must offer a username field");
    assert!(body.contains(r#"name="password""#), "the page must offer a password field");
    assert!(!body.contains(r#"name="code""#), "there is no pairing code form any more");
    assert!(!body.contains(r#"name="device""#), "there is no device-pair form any more");

    let response = browser
        .post("/app/login")
        .form(&[
            ("username", "mo"),
            ("password", "a-good-password"),
        ])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "a good password signs in");
    let set_cookie = response
        .headers()
        .get("set-cookie")
        .expect("a session cookie")
        .to_str()
        .expect("cookie text")
        .to_string();
    assert!(set_cookie.contains("HttpOnly"), "the cookie is HttpOnly");
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    browser.cookie = Some(cookie.clone());

    // The pages work, and the cookie is a session token — not an in-memory id.
    let bots = browser.get("/app/bots").send().await.expect("bots");
    assert_eq!(bots.status(), reqwest::StatusCode::OK);

    let sessions = app.store.list_sessions();
    assert_eq!(sessions.len(), 1, "one session, in the database: {sessions:?}");
    assert_eq!(sessions[0].username.as_deref(), Some("mo"));
    assert!(!sessions[0].paired);
    assert_eq!(sessions[0].label, "Web (browser)");
    // The cookie is the token; the row is keyed on its SHA-256, and the row does not expose the hash
    // (`SessionRow` has no such field, so a route cannot leak it).
    let token = cookie.trim_start_matches("dune_web=");
    let by_hash = app
        .store
        .session_by_token_hash(&crate::accounts::token_hash(token))
        .expect("the row is keyed on the hash of the cookie");
    assert_eq!(by_hash.id, sessions[0].id);
    assert!(!sessions[0].label.contains(token), "the label must not carry the token");

    // Revoking it from the device list is what a phone would do: the next page request is anonymous.
    assert!(app.store.revoke_session(&sessions[0].id, crate::pairing::now()));
    let after = browser.get("/app/bots").send().await.expect("after revoke");
    assert_eq!(
        after.status(),
        reqwest::StatusCode::SEE_OTHER,
        "a revoked session must not keep rendering pages"
    );
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------------------------
// First boot: the wizard, and the settings page that reads what it wrote
// ---------------------------------------------------------------------------------------------

/// The wizard as a browser gets it: the cookie it minted and the token its form carries.
async fn wizard_token(browser: &Browser) -> (String, String) {
    let response = browser.get("/setup").send().await.expect("setup");
    assert_eq!(response.status(), reqwest::StatusCode::OK, "the wizard is served before setup");
    let set_cookie = response
        .headers()
        .get("set-cookie")
        .expect("the wizard mints its own form token")
        .to_str()
        .expect("cookie text")
        .to_string();
    assert!(set_cookie.contains("HttpOnly"), "the token is not readable by script");
    assert!(set_cookie.contains("SameSite=Strict"), "the token does not ride a cross-site form");
    assert!(set_cookie.contains("Path=/setup"), "scoped to the one page that uses it");
    let cookie = set_cookie.split(';').next().unwrap().to_string();
    let body = response.text().await.expect("body");
    let marker = "name=\"_csrf\" value=\"";
    let start = body.find(marker).expect("the form carries the token") + marker.len();
    let token = body[start..start + body[start..].find('"').expect("token end")].to_string();
    (cookie, token)
}

/// Take the `dune_web` cookie out of a response, the way a browser keeps it.
fn session_cookie(response: &reqwest::Response) -> String {
    response
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("dune_web="))
        .map(|value| value.split(';').next().unwrap().to_string())
        .expect("a session cookie")
}

/// Run the wizard end to end and return the browser it signed in.
async fn run_wizard(
    browser: &mut Browser,
    username: &str,
    host_name: &str,
    exposure: &str,
) -> reqwest::Response {
    let (cookie, token) = wizard_token(browser).await;
    browser.cookie = Some(cookie);
    browser
        .post("/setup")
        .form(&[
            ("_csrf", token.as_str()),
            ("username", username),
            ("password", SETUP_PASSWORD),
            ("confirmation", SETUP_PASSWORD),
            ("host_name", host_name),
            ("exposure", exposure),
        ])
        .send()
        .await
        .expect("post setup")
}

/// Before the first account, every page is the wizard's — including the sign-in page — and the
/// wizard is one screen with the two choices and the honest warning about what the password is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn before_the_first_user_every_page_is_the_wizard() {
    let (browser, _web, app, dir) = boot_fresh("setup-only").await;
    for path in [
        "/app",
        "/app/bots",
        "/app/bots/aria",
        "/app/cards",
        "/app/providers",
        "/app/settings",
        "/app/login",
    ] {
        let response = browser.get(path).send().await.expect("get");
        assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "{path}");
        assert_eq!(
            response.headers()["location"],
            "/setup",
            "{path} must send a browser with no account to the wizard"
        );
        assert!(response.headers().get("set-cookie").is_none(), "{path} must not mint a session");
    }
    assert_eq!(browser.get("/").send().await.expect("root").headers()["location"], "/app");

    let response = browser.get("/setup").send().await.expect("setup");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let csp = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("script-src 'self'"), "the wizard is under the same CSP: {csp}");
    let body = response.text().await.expect("body");
    assert!(body.contains("Set up Dunebot"), "{body}");
    assert!(body.contains("Your account"));
    assert!(body.contains("How will you reach this host?"));
    assert!(body.contains("This computer or my LAN"));
    assert!(body.contains("Tailscale"));
    assert!(
        body.contains("the password is the whole perimeter"),
        "the LAN choice must say what it costs"
    );
    assert!(body.contains("duned user reset"), "the recovery note names the only remedy");
    assert!(body.contains("TS_AUTHKEY"), "the tailnet choice says what it takes");
    assert!(!body.contains("<script>"), "no inline script on the wizard");
    no_duplicate_attributes("/setup", &body);
    assert_eq!(app.store.count_users(), 0, "reading the wizard creates nothing");
    std::fs::remove_dir_all(&dir).ok();
}

/// POST creates the owner, signs the browser in, writes the record — and then the wizard is gone for
/// good: a second visit and a second POST are both 404, and there is exactly one account.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wizard_creates_the_owner_and_marks_setup_complete() {
    let (mut browser, _web, app, dir) = boot_fresh("setup-create").await;
    let response = run_wizard(&mut browser, "mo", "studio", "lan").await;
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/app/bots", "setup lands in the app");
    let cookie = session_cookie(&response);
    browser.cookie = Some(cookie);

    // The browser is signed in: the bot list renders rather than redirecting.
    assert_eq!(browser.get("/app/bots").send().await.expect("bots").status(), reqwest::StatusCode::OK);

    // One account, hashed with the same parameters as `duned user add`.
    assert_eq!(app.store.count_users(), 1);
    let user = app.store.user_by_username("mo").expect("the owner exists");
    assert!(user.pw_hash.starts_with("$argon2id$"));
    assert!(crate::accounts::verify_password(&user.pw_hash, SETUP_PASSWORD));
    assert!(!user.pw_hash.contains(SETUP_PASSWORD), "the password is never stored in the clear");

    // What setup recorded, in one document: the choice, what was observed, the name, and when.
    let record = crate::setup::load(&app.store).expect("the setup record");
    assert_eq!(record.exposure, crate::setup::Exposure::Lan);
    assert_eq!(record.observed, crate::setup::Exposure::Lan);
    assert_eq!(record.host_name, "studio");
    assert!(record.completed_at > 0.0);
    assert_eq!(
        app.store
            .doc_or(crate::setup::DOCUMENT_KEY, serde_json::Value::Null)
            .get("exposure")
            .and_then(|value| value.as_str()),
        Some("lan"),
        "the record is a documents row, readable without this build"
    );

    // Gone: no second first owner, by either verb.
    assert_eq!(browser.get("/setup").send().await.expect("again").status(), reqwest::StatusCode::NOT_FOUND);
    let again = browser
        .post("/setup")
        .form(&[
            ("_csrf", "whatever"),
            ("username", "someone"),
            ("password", SETUP_PASSWORD),
            ("confirmation", SETUP_PASSWORD),
        ])
        .send()
        .await
        .expect("post again");
    assert_eq!(again.status(), reqwest::StatusCode::NOT_FOUND, "the wizard never renders again");
    assert_eq!(app.store.count_users(), 1, "there is one owner and there is no second first user");
    std::fs::remove_dir_all(&dir).ok();
}

/// A bad password, a mismatch and a missing token change nothing, and the password is never echoed
/// back into the page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wizard_refuses_what_it_cannot_use_and_never_echoes_the_password() {
    let (mut browser, _web, app, dir) = boot_fresh("setup-refuse").await;
    let (cookie, token) = wizard_token(&browser).await;
    browser.cookie = Some(cookie);

    // Too short.
    let short = browser
        .post("/setup")
        .form(&[
            ("_csrf", token.as_str()),
            ("username", "mo"),
            ("password", "sevench"),
            ("confirmation", "sevench"),
        ])
        .send()
        .await
        .expect("post setup");
    assert_eq!(short.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    let body = short.text().await.expect("body");
    assert!(body.contains("at least 8"), "{body}");
    assert!(!body.contains("sevench"), "the password must never be echoed into the page");

    // The confirmation does not match.
    let mismatch = browser
        .post("/setup")
        .form(&[
            ("_csrf", token.as_str()),
            ("username", "mo"),
            ("password", SETUP_PASSWORD),
            ("confirmation", "set-up-passwerd"),
        ])
        .send()
        .await
        .expect("post setup");
    assert_eq!(mismatch.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    assert!(mismatch.text().await.unwrap().contains("do not match"));

    // A form this process did not hand out — no cookie at all.
    let bare = Browser::new(browser.base.clone())
        .post("/setup")
        .form(&[
            ("_csrf", token.as_str()),
            ("username", "mo"),
            ("password", SETUP_PASSWORD),
            ("confirmation", SETUP_PASSWORD),
        ])
        .send()
        .await
        .expect("post without a token");
    assert_eq!(bare.status(), reqwest::StatusCode::FORBIDDEN);
    assert!(bare.text().await.unwrap().contains("Reload the setup page"));

    // And a token that does not match the cookie it was sent with.
    let wrong = browser
        .post("/setup")
        .form(&[
            ("_csrf", "not-the-token"),
            ("username", "mo"),
            ("password", SETUP_PASSWORD),
            ("confirmation", SETUP_PASSWORD),
        ])
        .send()
        .await
        .expect("post with a wrong token");
    assert_eq!(wrong.status(), reqwest::StatusCode::FORBIDDEN);

    assert_eq!(app.store.count_users(), 0, "nothing was created by any refused form");
    assert!(crate::setup::load(&app.store).is_none(), "a refused form records nothing");
    std::fs::remove_dir_all(&dir).ok();
}

/// Settings is the apps' settings, named one for one: every pane the Mac's window has is a row
/// here, each row either opens a page that really performs it or is drawn disabled with the reason
/// in its title — never a dead link, never a silent omission.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_settings_page_lists_every_pane_the_mac_has_and_no_dead_link() {
    let (mut browser, _web, app, dir) = boot_fresh("settings-panes").await;
    let response = run_wizard(&mut browser, "mo", "studio", "lan").await;
    browser.cookie = Some(session_cookie(&response));
    let body = browser.get("/app/settings").send().await.expect("settings").text().await.expect("body");

    // `SettingsSection` in `Apps/DuneMac/Views/MacSettingsView.swift`, title for title.
    for pane in ["Chat", "Bots", "Approvals", "Agent runtimes", "Integrations", "Computer",
                 "Connection", "Desktop", "Vault", "Appearance", "Notifications", "Caching", "Jobs",
                 "Shortcuts", "About"] {
        assert!(body.contains(&format!("class=\"settings-label\">{pane}<")),
                "Settings has no row for the Mac's `{pane}` pane: {body}");
    }
    // …and the bot-level settings the apps keep in the bot panel.
    for row in ["Bot defaults — persona, soul, memory", "Categories", "Routines", "Skills",
                "MCP servers", "Sign out", "Host name"] {
        assert!(body.contains(row), "Settings does not name `{row}`: {body}");
    }

    // Every link goes to a page this app serves; nothing is `href="#"`.
    assert!(!body.contains("href=\"#\""), "a dead link is exactly what this page must not have: {body}");
    for href in body.match_indices("href=\"/app/").map(|(at, _)| {
        let rest = &body[at + 6..];
        &rest[..rest.find('"').unwrap()]
    }) {
        // The shell's own `<link>`/`<script>` are assets this process serves, not destinations.
        assert!(["/app/bots", "/app/providers", "/app/cards", "/app/settings", "/app/search",
                 "/app/defaults", "/app/categories", "/app/routines", "/app/rooms/new"]
                    .contains(&href)
                || href.starts_with("/app/bots/")
                || href.starts_with("/app/rooms/")
                || href.starts_with("/app/assets/"),
                "Settings links to {href}, which is not a page this app answers");
    }
    // A disabled row carries its reason, so it is never a control that silently does nothing.
    let disabled = body.matches("class=\"settings-disabled\"").count();
    assert!(disabled >= 4, "the app's unported panes are drawn, not omitted: {body}");
    assert_eq!(body.matches("class=\"settings-disabled\" title=\"").count(), disabled,
               "every disabled row says why in its title");
    // The BOTS rows are pages now: each one is a link, and none of them is a badge any more.
    for href in ["/app/defaults", "/app/categories", "/app/routines"] {
        assert!(body.contains(&format!("href=\"{href}\"")), "the BOTS row for {href} is not a link: {body}");
    }
    no_duplicate_attributes("/app/settings", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// The settings page shows the mode setup recorded and the mode the host is running, and the Change
/// control refuses a switch this process cannot see — silently recording "Tailscale" on a plain port
/// is exactly the lie this test exists to prevent.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_shows_the_recorded_mode_and_refuses_a_switch_it_cannot_see() {
    let (mut browser, _web, app, dir) = boot_fresh("settings-mode").await;
    let response = run_wizard(&mut browser, "mo", "studio", "lan").await;
    browser.cookie = Some(session_cookie(&response));

    let page = browser.get("/app/settings").send().await.expect("settings");
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let body = page.text().await.expect("body");
    assert!(body.contains("Connection"));
    assert!(body.contains("This computer or my LAN"), "the recorded mode is shown: {body}");
    assert!(body.contains("studio"), "the host's name is shown");
    assert!(body.contains("Change"), "there is a Change control");
    assert!(body.contains("it cannot switch it"), "the control explains what it is");
    no_duplicate_attributes("/app/settings", &body);

    let csrf = browser.csrf_from("/app/settings").await;
    let refused = browser
        .post("/app/settings/exposure")
        .form(&[("_csrf", csrf.as_str()), ("exposure", "tailscale")])
        .send()
        .await
        .expect("switch");
    assert_eq!(refused.status(), reqwest::StatusCode::CONFLICT, "a mode it cannot see is refused");
    let refusal = refused.text().await.expect("body");
    assert!(refusal.contains("Nothing was changed"), "{refusal}");
    assert!(
        refusal.contains("This computer or my LAN"),
        "the refusal names what is running: {refusal}"
    );
    assert_eq!(
        crate::setup::load(&app.store).expect("record").exposure,
        crate::setup::Exposure::Lan,
        "a refused switch leaves the record alone"
    );

    // Recording what is actually running is allowed, and is not a "silent" switch: it is a form.
    let saved = browser
        .post("/app/settings/exposure")
        .form(&[("_csrf", csrf.as_str()), ("exposure", "lan")])
        .send()
        .await
        .expect("record");
    assert_eq!(saved.status(), reqwest::StatusCode::OK);
    assert!(saved.text().await.unwrap().contains("Recorded"));
    std::fs::remove_dir_all(&dir).ok();
}

/// With the sidecar running, the wizard says so and gives the address — and never claims to have
/// joined anything. Choosing Tailscale then records Tailscale, because it is what is running.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wizard_says_when_the_sidecar_is_running_and_never_claims_a_join() {
    let tailnet = crate::setup::Tailnet {
        sidecar: true,
        authkey: true,
        dns_name: Some("studio.example.ts.net".to_string()),
    };
    let (mut browser, _web, app, dir) = boot_fresh_with_tailnet("setup-sidecar", tailnet).await;
    let body = browser.get("/setup").send().await.expect("setup").text().await.expect("body");
    assert!(body.contains("The tailscale sidecar is running"), "{body}");
    assert!(body.contains("https://studio.example.ts.net/"), "the address to open: {body}");
    assert!(!body.contains("has joined"), "nothing here joins a tailnet");
    assert!(!body.contains("configured Tailscale for you"));

    let response = run_wizard(&mut browser, "mo", "studio", "tailscale").await;
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    let record = crate::setup::load(&app.store).expect("record");
    assert_eq!(record.exposure, crate::setup::Exposure::Tailscale);
    assert_eq!(record.observed, crate::setup::Exposure::Tailscale);
    assert_eq!(record.tailnet_name.as_deref(), Some("studio.example.ts.net"));
    std::fs::remove_dir_all(&dir).ok();
}

/// No sidecar, no key: the tailnet is described as something to start, not something that happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_wizard_does_not_pretend_a_tailnet_was_configured() {
    let (browser, _web, _app, dir) = boot_fresh("setup-no-tailnet").await;
    let body = browser.get("/setup").send().await.expect("setup").text().await.expect("body");
    assert!(body.contains("No tailnet is configured on this host"), "{body}");
    assert!(body.contains("start the compose profile"), "it says what to do: {body}");
    assert!(body.contains("Nothing here joins a tailnet"));
    assert!(!body.contains("has joined"));
    std::fs::remove_dir_all(&dir).ok();
}

/// A host set up by `duned user add` has no record — and says so rather than inventing one. The
/// settings page then records what is running, which is how a headless host gets a name and a mode.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cli_set_up_host_has_no_record_and_can_record_what_is_running() {
    let (dir, state) = boot_dir("setup-cli");
    let hash = crate::accounts::hash_password(SETUP_PASSWORD).expect("hash");
    assert!(state
        .store
        .create_user("cli-owner", "mo", &hash, &crate::accounts::params_label()));
    let (mut browser, _web, app, dir) =
        serve(Web::new(Arc::clone(&state), dir.clone()), dir).await;

    // The wizard is already gone; the sign-in page is the ordinary one.
    let setup = browser.get("/setup").send().await.expect("setup");
    assert_eq!(setup.status(), reqwest::StatusCode::NOT_FOUND);

    // Sign in the one way there is: the account `duned user add` wrote.
    browser.sign_in(&app).await;

    let body = browser.get("/app/settings").send().await.expect("settings").text().await.expect("body");
    assert!(body.contains("No setup record yet"), "{body}");
    assert!(body.contains("duned user add"), "the page says how it was set up: {body}");

    let csrf = browser.csrf_from("/app/settings").await;
    let saved = browser
        .post("/app/settings/exposure")
        .form(&[("_csrf", csrf.as_str()), ("exposure", "lan")])
        .send()
        .await
        .expect("record");
    assert_eq!(saved.status(), reqwest::StatusCode::OK);
    assert_eq!(
        crate::setup::load(&app.store).expect("a record now exists").exposure,
        crate::setup::Exposure::Lan
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A wrong password answers the same sentence the JSON route answers, and no cookie.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_password_on_the_page_says_what_the_route_says() {
    let (browser, _web, app, dir) = boot("account-wrong").await;
    let hash = crate::accounts::hash_password("a-good-password").expect("hash");
    assert!(app
        .store
        .create_user("user-1", "mo", &hash, &crate::accounts::params_label()));

    let response = browser
        .post("/app/login")
        .form(&[("mode", "account"), ("username", "mo"), ("password", "not-it-at-all")])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("set-cookie").is_none(), "a failure mints nothing");
    let body = response.text().await.expect("body");
    assert!(
        body.contains(crate::accounts::LOGIN_FAILED),
        "the page must repeat the one failure sentence, not invent a second"
    );
    // The same answer for a name that does not exist.
    let unknown = browser
        .post("/app/login")
        .form(&[("mode", "account"), ("username", "nobody"), ("password", "not-it-at-all")])
        .send()
        .await
        .expect("login");
    assert_eq!(unknown.status(), reqwest::StatusCode::UNAUTHORIZED);
    let unknown_body = unknown.text().await.expect("body");
    assert!(
        unknown_body.contains(crate::accounts::LOGIN_FAILED),
        "an unknown name must read identically"
    );
    std::fs::remove_dir_all(&dir).ok();
}


/// The bots page is where a host with no engine gets its first bot: the form posts to `/app/bots`,
/// which is the same implementation the API route calls, and lands back on the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_new_bot_form_creates_a_bot_and_returns_to_the_list() {
    let (mut browser, _web, app, dir) = boot("create-form").await;
    let csrf = browser.sign_in(&app).await;

    let response = browser
        .post("/app/bots")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("name", "aria"),
            ("harness", "opencode"),
            ("model", "test-model"),
            ("persona", "You are Aria."),
        ])
        .send()
        .await
        .expect("create");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "the form returns to the list");
    assert_eq!(response.headers()["location"], "/app/bots");
    assert!(
        dir.join("bots/aria/harness/binding.json").is_file(),
        "the binding a turn reads was written"
    );

    let body = browser.get("/app/bots").send().await.expect("list").text().await.expect("body");
    assert!(body.contains("aria"), "the new bot is the first row: {body}");
    assert!(body.contains("test-model"), "with the model it was given");
    no_duplicate_attributes("/app/bots", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// A create the API would refuse is refused here with its sentence, on the page the form is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_create_says_why_on_the_same_page() {
    let (mut browser, _web, app, dir) = boot("create-refused").await;
    let csrf = browser.sign_in(&app).await;
    let response = browser
        .post("/app/bots")
        .form(&[("_csrf", csrf.as_str()), ("name", "../etc"), ("harness", "opencode")])
        .send()
        .await
        .expect("create");
    assert_eq!(response.status(), reqwest::StatusCode::UNPROCESSABLE_ENTITY);
    let body = response.text().await.expect("body");
    assert!(body.contains("is not a bot name"), "{body}");
    assert!(!dir.join("bots").exists(), "nothing was created");
    std::fs::remove_dir_all(&dir).ok();
}

/// Deleting is two steps and no JavaScript: the GET asks, the POST (with the page's token and
/// `confirm=delete`) answers. A token without the confirmation changes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_delete_asks_first_and_needs_the_confirmation() {
    let (mut browser, _web, app, dir) = boot("delete-two-step").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let question = browser.get("/app/bots/aria/delete").send().await.expect("confirm page");
    assert_eq!(question.status(), reqwest::StatusCode::OK);
    let body = question.text().await.expect("body");
    assert!(body.contains("Delete aria?"), "{body}");
    assert!(body.contains(r#"name="confirm" value="delete""#), "{body}");
    // No inline script and no script attribute: the confirm step is markup a browser already
    // understands, not a dialog the app has to run code to show.
    assert!(!body.contains("window.confirm"), "{body}");
    assert!(!body.contains("onclick="), "{body}");
    assert!(!body.contains("onsubmit="), "{body}");
    no_duplicate_attributes("/app/bots/aria/delete", &body);

    // The token alone is not an answer: `confirm=delete` is the second half.
    let unanswered = browser
        .post("/app/bots/aria/delete")
        .form(&[("_csrf", csrf.as_str())])
        .send()
        .await
        .expect("unconfirmed");
    assert_eq!(unanswered.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(dir.join("bots/aria/harness/binding.json").exists(), "nothing was deleted");

    let confirmed = browser
        .post("/app/bots/aria/delete")
        .form(&[("_csrf", csrf.as_str()), ("confirm", "delete")])
        .send()
        .await
        .expect("delete");
    assert_eq!(confirmed.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(confirmed.headers()["location"], "/app/bots");
    assert!(!dir.join("bots/aria").exists(), "the bot's home is gone");
    let list = browser.get("/app/bots").send().await.expect("list").text().await.expect("body");
    assert!(!list.contains(r#"/app/bots/aria"#), "it is off the list: {list}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The provider page's own tests, in their own module: a host-level page, tested apart from the
/// bot pages it shares a shell with.
mod providers_page {
    use super::*;

    /// The host's logins, as a page: one password field, one form that posts, a mask afterwards.
    ///
    /// The value is never on the page — not in the confirm step, not in the table, not in a hidden
    /// input — and a form without the session's token writes nothing, exactly like every other write
    /// in this app.
    #[tokio::test]
    async fn the_providers_page_takes_a_key_and_shows_only_a_mask_afterwards() {
        const KEY: &str = "sk-ant-0123456789abcdef";
        let (mut browser, web, app, dir) = boot("providers").await;
        let csrf = browser.sign_in(&app).await;

        let page = browser.get("/app/providers").send().await.expect("page");
        assert_eq!(page.status(), reqwest::StatusCode::OK);
        let body = page.text().await.expect("body");
        // A password field, and no script: the CSP allows neither inline script nor an attribute.
        assert!(body.contains(r#"type="password" name="key""#), "{body}");
        assert!(body.contains(r#"action="/app/providers""#), "{body}");
        // The page's scripts are the shell's own external assets (the CSP is `script-src 'self'`);
        // nothing is inline and nothing is an attribute handler.
        assert!(body.contains(r#"<script src="/app/assets/"#), "{body}");
        assert_eq!(
            body.matches("<script").count(),
            body.matches(r#"<script src="/app/assets/"#).count(),
            "every script on this page is an external asset: {body}"
        );
        for banned in ["onclick=", "onsubmit=", "javascript:"] {
            assert!(!body.contains(banned), "{banned} is not allowed on this page: {body}");
        }
        assert!(body.contains("Agent runtimes"), "{body}");
        no_duplicate_attributes("/app/providers", &body);

        // A form with no CSRF token is refused before anything is written.
        let stale = browser
            .post("/app/providers")
            .form(&[("driver", "opencode"), ("provider", "anthropic"), ("key", KEY)])
            .send()
            .await
            .expect("stale form");
        assert_eq!(stale.status(), reqwest::StatusCode::FORBIDDEN);
        assert!(!web.home.join("harness/opencode/auth.json").exists());

        // The real form.
        let saved = browser
            .post("/app/providers")
            .form(&[
                ("_csrf", csrf.as_str()),
                ("driver", "opencode"),
                ("provider", "anthropic"),
                ("key", KEY),
                ("label", "team key"),
            ])
            .send()
            .await
            .expect("save");
        assert_eq!(saved.status(), reqwest::StatusCode::OK);
        let body = saved.text().await.expect("body");
        assert!(!body.contains(KEY), "the key came back in the page: {body}");
        assert!(body.contains("••••cdef"), "the mask is on the page: {body}");
        assert!(body.contains("team key"), "{body}");

        // On disk: private, and the shape the CLI reads.
        let path = web.home.join("harness/opencode/auth.json");
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&path).expect("file").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "the login is owner-only");
        let stored: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&path).expect("read")).expect("json");
        assert_eq!(stored["anthropic"]["key"], KEY);

        // Reading the page again shows the mask and a remove button, never the value.
        let body = browser.get("/app/providers").send().await.expect("page").text().await.expect("body");
        assert!(!body.contains(KEY), "{body}");
        assert!(body.contains("••••cdef"), "{body}");
        assert!(body.contains(r#"action="/app/providers/delete""#), "{body}");

        // Remove, and the page says so.
        let gone = browser
            .post("/app/providers/delete")
            .form(&[("_csrf", csrf.as_str()), ("driver", "opencode"), ("provider", "anthropic")])
            .send()
            .await
            .expect("remove");
        assert_eq!(gone.status(), reqwest::StatusCode::OK);
        let body = gone.text().await.expect("body");
        assert!(!body.contains("••••cdef"), "{body}");
        assert!(!path.exists(), "the file is gone");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// One board row, shaped exactly as `GET /v1/harness` serialises it on this host.
    fn board_row(
        id: &'static str,
        version: Option<&str>,
        built: Option<&str>,
        update: Option<bool>,
        updatable: bool,
    ) -> crate::harness::update::Row {
        crate::harness::update::Row {
            id,
            display_name: match id {
                "opencode" => "OpenCode",
                "omp" => "OhMyPi (omp)",
                "codex" => "Codex",
                _ => "DeepSeek Harness",
            },
            installed: version.is_some(),
            version: version.map(str::to_string),
            version_number: version.and_then(crate::harness::update::version_number),
            version_source: "--version",
            built_version: built.map(str::to_string),
            upstream_version: None,
            relation: "unknown",
            update_available: update,
            updatable,
            note: if update == Some(true) && !updatable {
                crate::harness::drivers::find(id).map(|driver| {
                    crate::harness::update::not_updatable_with_tag(driver, Some("dunebot:full-test"))
                })
            } else {
                None
            },
            install_path: None,
            package: None,
        }
    }

    /// The version block draws the installed number, the image's pin and the host's marker — and the
    /// Update verb only where the host says the driver can be updated *and* is actually behind.
    #[test]
    fn the_version_block_marks_an_available_update_and_gates_the_button_on_the_host() {
        let row = board_row("codex", Some("0.171.0"), Some("0.172.0"), Some(true), true);
        let block = super::super::harness_update::versions(Some(&row), "codex", "csrf-token").into_string();
        assert!(block.contains("v0.171.0"), "{block}");
        assert!(block.contains("image"), "the built version sits beside the installed one: {block}");
        assert!(block.contains("0.172.0"), "the target version is named: {block}");
        assert!(block.contains("Update available"), "{block}");
        assert!(block.contains("data-harness-update"), "an updatable row draws the verb: {block}");
        assert!(block.contains("data-driver=\"codex\""), "{block}");
        assert!(block.contains("data-csrf=\"csrf-token\""), "{block}");
        // An npm driver's row never carries the npm-missing sentence: it has a button instead.
        assert!(!block.contains("not installed from npm"), "{block}");
        assert!(!block.contains("comes with this image"), "{block}");
    }

    /// The owner's page printed `vopencode v2.4.3` because the raw `--version` line was prefixed
    /// with another `v`. The normalised number is printed once, and the raw line is never prefixed.
    #[test]
    fn the_version_is_printed_once_and_only_the_number_gets_a_v() {
        let row = board_row("opencode", Some("opencode v2.4.3"), Some("2.4.3"), Some(false), false);
        let block = super::super::harness_update::versions(Some(&row), "opencode", "csrf").into_string();
        assert!(block.contains("v2.4.3"), "{block}");
        assert_eq!(block.matches("2.4.3").count(), 2, "installed once and the image pin once: {block}");
        assert!(!block.contains("vopencode"), "{block}");
        assert!(!block.contains("vomp/"), "{block}");
    }

    /// A host in step draws no marker, no sentence and no button: there is nothing to press, and a
    /// button that exists only to install the same version is the dead click the owner reported.
    #[test]
    fn a_row_in_step_draws_no_update_marker_and_no_button() {
        let row = board_row("omp", Some("omp/19.4.0"), Some("19.4.0"), Some(false), false);
        let block = super::super::harness_update::versions(Some(&row), "omp", "csrf").into_string();
        assert!(block.contains("Up to date"), "{block}");
        assert!(block.contains("v19.4.0"), "{block}");
        assert!(!block.contains("Update available"), "{block}");
        assert!(!block.contains("data-harness-update"), "no button in step: {block}");
        assert!(!block.contains("data-harness-note"), "no reason where there is no marker: {block}");
    }

    /// A driver in step that npm could install also draws no button: `updatable` alone is not a
    /// reason to offer a press.
    #[test]
    fn an_updatable_row_in_step_draws_no_button() {
        let row = board_row("codex", Some("0.172.0"), Some("0.172.0"), Some(false), true);
        let block = super::super::harness_update::versions(Some(&row), "codex", "csrf").into_string();
        assert!(block.contains("Up to date"), "{block}");
        assert!(!block.contains("data-harness-update"), "{block}");
    }

    /// A null answer is *unknown*: the host published no pin, and the page says so rather than
    /// calling a version it never compared "up to date".
    #[test]
    fn a_null_update_answer_is_unknown_and_never_up_to_date() {
        let row = board_row("codex", Some("0.171.0"), None, None, true);
        let block = super::super::harness_update::versions(Some(&row), "codex", "csrf").into_string();
        assert!(block.contains("No image version to compare against"), "{block}");
        assert!(!block.contains("Up to date"), "{block}");
        assert!(block.contains("no image version"), "{block}");
        assert!(!block.contains("data-harness-update"), "nothing to compare, nothing to press: {block}");
    }

    /// A driver the host genuinely cannot update has no button, and the host's own sentence says
    /// why (naming the architecture it has no binary for) so the page invents nothing.
    #[test]
    fn a_driver_that_cannot_be_updated_says_so_in_the_hosts_words() {
        let row = board_row("opencode", Some("2.4.3"), Some("2.4.4"), Some(true), false);
        let block = super::super::harness_update::versions(Some(&row), "opencode", "csrf").into_string();
        assert!(
            block.contains(&format!(
                "publishes no release binary for this host's {} architecture",
                std::env::consts::ARCH
            )),
            "{block}"
        );
        assert!(block.contains("is how it moves forward"), "{block}");
        assert!(block.contains("`dunebot:full-test`"), "the image is named: {block}");
        assert!(!block.contains("data-harness-update"), "no verb the host would refuse: {block}");
    }

    /// The page itself carries the board for every driver and still shows no credential value: the
    /// update path reads a driver id, a job id and a CSRF token, and nothing else.
    #[tokio::test]
    async fn the_harness_login_page_draws_the_board_and_still_shows_no_credential() {
        let (mut browser, _web, app, dir) = boot("providers-board").await;
        browser.sign_in(&app).await;
        let body = browser.get("/app/providers").send().await.expect("page").text().await.expect("body");
        for driver in ["opencode", "omp", "codex", "dsh"] {
            assert!(body.contains(&format!("data-harness-version=\"{driver}\"")), "{driver}: {body}");
        }
        // Every card carries the row's own marker (unknown, current, or available): the board is
        // read on this page, not assumed. Which one depends on the host's installed CLI and on
        // whether the vendor's newest release could be reached, so the state itself is not pinned
        // here — the wiring is.
        for driver in ["opencode", "omp", "codex", "dsh"] {
            assert!(body.contains(&format!("data-harness-marker=\"{driver}\"")), "{driver}: {body}");
        }
        // Nothing that looks like a stored key appears in the page.
        assert!(!body.contains("sk-ant-"), "{body}");
        std::fs::remove_dir_all(&dir).ok();
    }
}

// ---------------------------------------------------------------------------------------------
// Block cards (`docs/BLOCKS.md`)
// ---------------------------------------------------------------------------------------------

fn blocks_card(blocks: &str) -> String {
    format!("{{\"kind\":\"blocks\",\"blocks\":[{blocks}]}}")
}

/// A reply's marker line leaves the prose and becomes a slot the page hydrates. Only the marker's
/// own line goes: the lines around it are what the apps keep, so a blank line that spaced the card
/// out stays exactly where it was (markdown draws no paragraph for it).
#[test]
fn a_marker_becomes_a_slot_and_leaves_the_prose() {
    let reply = "November, at a glance.\n\n::card{id=\"nov-spend\" kind=\"blocks\" file=\"cards/nov-spend.json\"}\n";
    let scan = scan_cards(reply);
    assert_eq!(
        scan.cards,
        vec![CardRef { id: "nov-spend".to_string(), kind: "blocks".to_string() }]
    );
    assert_eq!(scan.prose, "November, at a glance.\n\n", "the marker's own line is all that goes");
    assert!(!scan.prose.contains("::card{"), "the marker is not prose");
}

/// Every kind is a card to the marker grammar: the apps' `CardMarker` never looks at `kind` to
/// decide a line is a marker, and a page that did would print an approval's grammar above its card.
#[test]
fn every_kind_of_marker_leaves_the_prose() {
    for kind in ["blocks", "approval", "task", "draft-email", "infographic"] {
        let reply = format!("Here it is.\n\n::card{{id=\"c-smp\" kind=\"{kind}\" file=\"cards/c-smp.json\"}}");
        let scan = scan_cards(&reply);
        assert_eq!(
            scan.cards,
            vec![CardRef { id: "c-smp".to_string(), kind: kind.to_string() }],
            "`{kind}` is a card"
        );
        assert_eq!(scan.prose, "Here it is.\n", "`{kind}` leaves no grammar behind");
    }
}

/// Everything the marker grammar does not accept stays exactly as it was typed: a sentence
/// containing a marker, a fenced example, an id the route would refuse, nested braces.
#[test]
fn only_a_well_formed_marker_is_taken_out_of_a_reply() {
    for reply in [
        "Here: ::card{id=\"a\" kind=\"blocks\" file=\"cards/a.json\"}",
        "::card{id=\"a b\" kind=\"blocks\" file=\"cards/a.json\"}",
        "```\n::card{id=\"a\" kind=\"blocks\" file=\"cards/a.json\"}\n```",
        "::card{id=\"a\" kind=\"blocks\" file=\"cards/{nested}.json\"}",
        "::card{id=\"a\" kind=\"\" file=\"cards/a.json\"}",
        "::card{id=\"a\" kind=\"blocks\"}",
    ] {
        let scan = scan_cards(reply);
        assert!(scan.cards.is_empty(), "{reply} is not a card");
        assert_eq!(scan.prose, reply, "{reply} is left alone");
    }
}

/// Two markers on consecutive lines are two slots and no gap: the rendered body has no empty
/// paragraph where the lines stood.
#[test]
fn two_markers_on_consecutive_lines_leave_no_blank_paragraph() {
    let body = message_markup(
        "aria",
        "assistant",
        22,
        "Two cards:\n\n::card{id=\"one\" kind=\"blocks\" file=\"cards/one.json\"}\n::card{id=\"two\" kind=\"infographic\" file=\"cards/two.json\"}",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains(r#"data-card="one""#), "{body}");
    assert!(body.contains(r#"data-card="two""#), "{body}");
    assert!(!body.contains("::card{"), "neither marker is drawn: {body}");
    assert!(!body.contains("<p></p>"), "the markers leave no blank paragraph: {body}");
}

/// The bot conversation draws the prose and the card, and the marker never reaches the page.
#[test]
fn a_message_draws_its_prose_and_its_card_and_never_the_marker() {
    let body = message_markup(
        "aria",
        "assistant",
        23,
        "Here is the cabin approval.\n\n::card{id=\"c-smp-approval\" kind=\"approval\" file=\"cards/c-smp-approval.json\"}",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains("Here is the cabin approval."), "the prose survives: {body}");
    assert!(body.contains(r#"data-card="c-smp-approval""#), "the marker became a slot: {body}");
    assert!(body.contains(r#"data-bot="aria""#), "the slot names the bot holding the card: {body}");
    assert!(!body.contains("::card{"), "the marker is not drawn: {body}");
}

/// A marker whose card cannot be read is removed too: its slot stands — saying the kind is not
/// drawn here — and the grammar is gone, never the raw line.
#[test]
fn a_marker_whose_card_never_resolves_still_shows_no_marker() {
    let body = message_markup(
        "aria",
        "assistant",
        24,
        "Gone.\n\n::card{id=\"no-such-card\" kind=\"blocks\" file=\"cards/no-such-card.json\"}",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains(r#"data-card="no-such-card""#), "the card's own slot stands: {body}");
    assert!(!body.contains("::card{"), "the marker is not drawn: {body}");

    // A kind the page has no renderer for keeps the card's own sentence where the marker was.
    let info = message_markup(
        "aria",
        "assistant",
        25,
        "::card{id=\"c-info\" kind=\"infographic\" file=\"cards/c-info.json\"}",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(info.contains("Card not available"), "the card's line stands in: {info}");
    assert!(!info.contains("::card{"), "the marker is not drawn: {info}");
}

/// A marker inside a fence is the syntax the reply is teaching, not a card.
#[test]
fn a_marker_inside_a_fence_is_drawn_literally() {
    let body = message_markup(
        "aria",
        "assistant",
        26,
        "The shape is:\n\n```\n::card{id=\"c-demo\" kind=\"blocks\" file=\"cards/c-demo.json\"}\n```",
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains("::card{id="), "the example stays literal: {body}");
    assert!(!body.contains("data-card="), "a fenced marker is not a card: {body}");
    assert!(body.contains("<pre"), "it is drawn as code: {body}");
}

/// The page the owner already has: a signed-in browser, a bot with a binding, a card file.
async fn page_with_card(tag: &str, id: &str, body: &str) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let (mut browser, web, app, dir) = boot(tag).await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let cards = dir.join("bots").join("aria").join("harness").join("cards");
    std::fs::create_dir_all(&cards).expect("cards dir");
    std::fs::write(cards.join(format!("{id}.json")), body).expect("card file");
    browser.sign_in(&app).await;
    (browser, web, app, dir)
}

/// The card a bot wrote is served to the page as the same document the apps receive.
#[tokio::test]
async fn a_written_block_card_comes_back_to_the_page() {
    let body = blocks_card(
        r#"{"type":"kpis","items":[{"label":"Spent","value":18400,"unit":"₹"},{"label":"Budget","value":22000,"unit":"₹"}]}"#,
    );
    let (browser, _web, _app, _dir) = page_with_card("blocks-ok", "nov-spend", &body).await;
    let response = browser
        .get("/app/bots/aria/cards/nov-spend")
        .header("accept", "application/json")
        .send()
        .await
        .expect("card");
    assert_eq!(response.status(), 200, "a card the host validated is served");
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["card"]["kind"], "blocks");
    assert_eq!(body["card"]["blocks"][0]["type"], "kpis");
    assert_eq!(body["final"], true, "a block list is a still picture");
    assert!(body["mtime"].as_str().unwrap_or_default().ends_with('Z'));
}

/// Each of the three `card.v1` kinds the apps draw gets its own slot, and its slot says the page is
/// drawing it — not that the card is unavailable. The marker itself never reaches the page.
#[test]
fn every_native_card_kind_gets_its_own_slot() {
    for kind in ["approval", "task", "draft-email"] {
        let body = message_markup(
            "aria",
            "assistant",
            31,
            &format!(
                "Here it is.\n\n::card{{id=\"c-native\" kind=\"{kind}\" file=\"cards/c-native.json\"}}"
            ),
            store::now(),
            &[],
            None,
            "csrf",
        )
        .into_string();
        assert!(body.contains(&format!(r#"data-kind="{kind}""#)), "`{kind}` is its own slot: {body}");
        assert!(body.contains("Drawing the card…"), "`{kind}` is drawn by the page: {body}");
        assert!(!body.contains("Card not available"), "`{kind}` is not refused before it is read: {body}");
        assert!(!body.contains("::card{"), "`{kind}` leaves no marker: {body}");
        assert!(body.contains(r#"data-bot="aria""#), "`{kind}` names the home of its file: {body}");
    }
}

/// A room draws the same slot as the conversation — the card is not a bot-page privilege.
#[test]
fn a_room_draws_an_approval_the_same_way() {
    let event = json!({
        "kind": "message.member",
        "text": "The cabin, then?\n\n::card{id=\"c-cabin\" kind=\"approval\" file=\"cards/c-cabin.json\"}",
        "at": store::now(),
        "actor": { "kind": "bot", "id": "aria", "profile": "aria", "label": "aria" },
    });
    let room = super::rooms::render_event(&event).into_string();
    assert!(room.contains(r#"data-kind="approval""#), "the room draws the slot: {room}");
    assert!(room.contains("Drawing the card…"), "the room promises the card: {room}");
    assert!(!room.contains("Card not available"), "and does not refuse it: {room}");
    assert!(!room.contains("::card{"), "the room draws no marker: {room}");
}

/// A kind with no renderer in the browser still says so, in one line, and never prints the grammar.
#[test]
fn a_kind_the_page_cannot_draw_still_says_so() {
    for kind in ["infographic", "secure-entry"] {
        let body = message_markup(
            "aria",
            "assistant",
            32,
            &format!("A glance.\n\n::card{{id=\"c-other\" kind=\"{kind}\" file=\"cards/c-other.json\"}}"),
            store::now(),
            &[],
            None,
            "csrf",
        )
        .into_string();
        assert!(body.contains(&format!(r#"data-kind="{kind}""#)), "`{kind}` keeps its slot: {body}");
        assert!(body.contains("Card not available"), "`{kind}` is not drawn here: {body}");
        assert!(!body.contains("Drawing the card…"), "`{kind}` is not promised: {body}");
        assert!(!body.contains("::card{"), "`{kind}` leaves no marker: {body}");
    }
}

/// An approval reaches the page with its buttons' own `send` text, byte for byte: the page presses
/// the button and sends that text as a message, so the host and the browser cannot disagree about
/// what was said.
#[tokio::test]
async fn an_approval_card_reaches_the_page_with_its_actions_verbatim() {
    let card = json!({
        "schema": "card.v1",
        "kind": "approval",
        "title": "Book the cabin?",
        "status": { "state": "awaiting-approval" },
        "body": [{ "type": "text", "text": "Two nights, 240 €." }],
        "actions": [
            { "label": "Approve", "send": "APPROVE c-9b book the cabin", "style": "primary" },
            { "label": "No", "send": "NO c-9b", "style": "danger" }
        ],
        "resolved": null
    })
    .to_string();
    let (browser, _web, _app, _dir) = page_with_card("approval-ok", "c-9b", &card).await;
    let response = browser
        .get("/app/bots/aria/cards/c-9b")
        .header("accept", "application/json")
        .send()
        .await
        .expect("card");
    assert_eq!(response.status(), 200, "an approval the host validated is served");
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["card"]["kind"], "approval");
    assert_eq!(body["card"]["title"], "Book the cabin?");
    assert_eq!(body["card"]["actions"][0]["send"], "APPROVE c-9b book the cabin");
    assert_eq!(body["card"]["actions"][1]["send"], "NO c-9b");
    assert_eq!(body["card"]["actions"][0]["style"], "primary");
    assert_eq!(body["card"]["body"][0]["text"], "Two nights, 240 €.");
}

/// A draft-email reaches the page with its subject, recipients and body — the three values the
/// draft layout draws and the Copy control puts on the clipboard.
#[tokio::test]
async fn a_draft_email_card_reaches_the_page_as_its_fields() {
    let card = json!({
        "schema": "card.v1",
        "kind": "draft-email",
        "title": "To the landlord",
        "status": { "state": "pending" },
        "email": {
            "to": "hausverwaltung@example.de",
            "cc": "mo@example.de",
            "subject": "Broken radiator",
            "bodyText": "Guten Tag,\n\ndie Heizung ist kalt.\n\nMit freundlichen Grüßen"
        }
    })
    .to_string();
    let (browser, _web, _app, _dir) = page_with_card("draft-ok", "c-mail", &card).await;
    let response = browser
        .get("/app/bots/aria/cards/c-mail")
        .header("accept", "application/json")
        .send()
        .await
        .expect("card");
    assert_eq!(response.status(), 200, "a draft the host validated is served");
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["card"]["kind"], "draft-email");
    assert_eq!(body["card"]["email"]["subject"], "Broken radiator");
    assert_eq!(body["card"]["email"]["to"], "hausverwaltung@example.de");
    assert_eq!(body["card"]["email"]["cc"], "mo@example.de");
    assert_eq!(
        body["card"]["email"]["bodyText"],
        "Guten Tag,\n\ndie Heizung ist kalt.\n\nMit freundlichen Grüßen"
    );
}

/// A broken card is refused where it is read, with the one sentence a bot can act on.
#[tokio::test]
async fn a_broken_block_card_is_a_sentence_on_the_page() {
    let body = blocks_card(r#"{"type":"chartt"}"#);
    let (browser, _web, _app, _dir) = page_with_card("blocks-bad", "broken", &body).await;
    let response = browser
        .get("/app/bots/aria/cards/broken")
        .header("accept", "application/json")
        .send()
        .await
        .expect("card");
    assert_eq!(response.status(), 422);
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["error"], "bad_card");
    let detail = body["detail"].as_str().expect("a sentence");
    assert!(detail.starts_with("block 0 has type `chartt`, which this host does not draw ("), "{detail}");
}

/// No cookie, no card: the page route is behind the same gate as the page itself.
#[tokio::test]
async fn a_card_is_not_readable_without_a_session() {
    let (browser, _web, app, dir) = boot("blocks-anon").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_user(&app);
    let response = browser
        .get("/app/bots/aria/cards/anything")
        .header("accept", "application/json")
        .send()
        .await
        .expect("card");
    assert_eq!(response.status(), 401);
    let body: Value = response.json().await.expect("json");
    assert_eq!(body["error"], "sign_in");
}

/// The conversation page carries the renderer, and a reply with a marker leaves a slot for it.
#[tokio::test]
async fn the_conversation_page_carries_the_renderer_and_a_slot() {
    let (mut browser, _web, app, dir) = boot("blocks-page").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;
    seed_row(
        &app,
        "aria",
        "assistant",
        "November, at a glance.\n\n::card{id=\"nov-spend\" kind=\"blocks\" file=\"cards/nov-spend.json\"}",
    );
    let page = browser
        .get("/app/bots/aria")
        .send()
        .await
        .expect("page")
        .text()
        .await
        .expect("body");
    assert!(page.contains("/app/assets/blocks.js"), "the page loads the renderer");
    assert!(page.contains("data-card=\"nov-spend\""), "the marker became a slot");
    assert!(!page.contains("::card{"), "the marker is not left in the bubble");
    assert!(page.contains("November, at a glance."), "the prose around it survives");
}

/// A room draws a member's card exactly as the conversation does: the marker leaves the words, the
/// slot names the bot whose home holds the card, and the markup carries no `::card{`. The room page
/// draws each line with this one function, so testing it is testing the page's transcript.
#[test]
fn a_room_draws_a_card_the_same_way_the_conversation_does() {
    let event = json!({
        "kind": "message.member",
        "text": "November, at a glance.\n\n::card{id=\"nov-spend\" kind=\"blocks\" file=\"cards/nov-spend.json\"}",
        "at": store::now(),
        "actor": { "kind": "bot", "id": "aria", "profile": "aria", "label": "aria" },
    });
    let room = super::rooms::render_event(&event).into_string();
    assert!(room.contains("November, at a glance."), "the room draws the prose: {room}");
    assert!(room.contains(r#"data-card="nov-spend""#), "the room draws the slot: {room}");
    assert!(room.contains(r#"data-bot="aria""#), "the slot names the bot holding the card: {room}");
    assert!(!room.contains("::card{"), "the room draws no marker: {room}");
    assert!(!room.contains("<p></p>"), "the marker leaves no blank paragraph: {room}");

    // The same event, as the conversation draws it: the two surfaces agree line for line on the
    // card's slot.
    let body = message_markup(
        "aria",
        "assistant",
        27,
        event["text"].as_str().unwrap_or_default(),
        store::now(),
        &[],
        None,
        "csrf",
    )
    .into_string();
    assert!(body.contains(r#"data-card="nov-spend""#), "{body}");
    assert!(!body.contains("::card{"), "{body}");
}
// The palettes: the page wears the app's eight, and Settings is where the choice is made
// ---------------------------------------------------------------------------------------------

/// Every page carries the palette on `<html>` — that is what `app.css`'s blocks key off — and a
/// browser that never chose wears Midnight, which is also the `html` block's own default.
#[tokio::test]
async fn a_page_wears_midnight_until_the_browser_chose_another() {
    let (mut browser, _web, app, _dir) = boot("theme-default").await;
    browser.sign_in(&app).await;

    let page = browser.get("/app/bots").send().await.expect("bots").text().await.expect("body");
    assert!(
        page.contains(r#"<html lang="en" data-theme="midnight">"#),
        "a browser with no theme cookie wears Midnight: {}",
        &page[..page.len().min(400)]
    );
    assert!(page.contains(r#"content="dark""#), "Midnight is a dark palette");

    // The sign-in frame is a page too: it reads the same cookie, so a Parchment reader is not
    // dropped back onto a black field by signing out.
    let mut parchment = reqwest::Client::new();
    let login = parchment
        .get(format!("{}/app/login", browser.base))
        .header("cookie", "dunebot.theme=parchment")
        .send()
        .await
        .expect("login")
        .text()
        .await
        .expect("body");
    assert!(login.contains(r#"data-theme="parchment""#), "the sign-in page wears the choice");
    assert!(login.contains(r#"content="light""#), "Parchment tells the browser it is a light page");

    // A palette this build does not publish resolves to Midnight, exactly as
    // `ThemeCatalog.theme(id:)` resolves an id that is no longer in the catalogue.
    let stale = parchment
        .get(format!("{}/app/login", browser.base))
        .header("cookie", "dunebot.theme=solarized")
        .send()
        .await
        .expect("login")
        .text()
        .await
        .expect("body");
    assert!(stale.contains(r#"data-theme="midnight""#), "an unknown palette wears the default");
}

/// Settings → Appearance is the app's picker: the same eight names, in the same order, and a choice
/// that is written to this browser and nowhere else.
#[tokio::test]
async fn the_appearance_card_lists_the_apps_eight_and_records_the_choice_on_this_browser() {
    let (mut browser, _web, app, _dir) = boot("theme-settings").await;
    let csrf = browser.sign_in(&app).await;

    let page = browser.get("/app/settings").send().await.expect("settings").text().await.expect("body");
    assert!(page.contains("Appearance"), "the card is on the settings page");
    let ids: Vec<&str> = theme::ALL.iter().map(|theme| theme.id).collect();
    let mut at = 0;
    for theme in &theme::ALL {
        let marker = format!(r#"name="theme" value="{}""#, theme.id);
        let found = page[at..].find(&marker).unwrap_or_else(|| {
            panic!("the picker does not offer {} ({marker})", theme.id)
        });
        at += found + marker.len();
        assert!(page.contains(theme.name), "the picker prints {}", theme.name);
    }
    assert_eq!(ids.first(), Some(&"midnight"), "Midnight is the first chip, as in the apps");
    // The chip this browser is wearing is the one that arrives checked.
    let midnight = page.find(r#"name="theme" value="midnight""#).expect("Midnight's radio");
    let tail = &page[midnight..page.len().min(midnight + 240)];
    assert!(tail.contains("checked"), "Midnight arrives checked: {tail}");

    let saved = browser
        .post("/app/settings/theme")
        .form(&[("_csrf", csrf.as_str()), ("theme", "nord")])
        .send()
        .await
        .expect("post");
    assert_eq!(saved.status(), reqwest::StatusCode::SEE_OTHER);
    let cookie = saved
        .headers()
        .get("set-cookie")
        .expect("a theme cookie")
        .to_str()
        .expect("cookie text")
        .to_string();
    assert!(cookie.starts_with("dunebot.theme=nord;"), "{cookie}");
    assert!(cookie.contains("HttpOnly"), "no script needs to read the choice: {cookie}");

    // Land on the page the redirect names with the cookie the browser was given, and the whole
    // document is drawn in the palette that was chosen. One `Cookie` header, as a browser sends it:
    // the session's own cookie and the palette's side by side.
    browser.cookie = Some(format!(
        "{}; dunebot.theme=nord",
        browser.cookie.clone().unwrap_or_default()
    ));
    let themed = browser
        .get("/app/settings?saved=1")
        .send()
        .await
        .expect("settings")
        .text()
        .await
        .expect("body");
    assert!(themed.contains(r#"data-theme="nord""#));
    assert!(themed.contains("This browser now wears Nord."), "the page says what it did");
}

/// An id this build does not ship is refused with a sentence, and the palette it was already wearing
/// is still the one it wears: nothing is written on a refusal.
#[tokio::test]
async fn a_palette_this_build_does_not_ship_changes_nothing() {
    let (mut browser, _web, app, _dir) = boot("theme-refused").await;
    let csrf = browser.sign_in(&app).await;

    let refused = browser
        .post("/app/settings/theme")
        .form(&[("_csrf", csrf.as_str()), ("theme", "solarized")])
        .send()
        .await
        .expect("post");
    assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST);
    assert!(refused.headers().get("set-cookie").is_none(), "a refusal writes no cookie");
    let body = refused.text().await.expect("body");
    assert!(body.contains("Nothing was changed"), "{body}");

    // The same form without the page's token is refused before the palette is even looked at.
    let stale = browser
        .post("/app/settings/theme")
        .form(&[("theme", "nord")])
        .send()
        .await
        .expect("post");
    assert_eq!(stale.status(), reqwest::StatusCode::FORBIDDEN);
}

/// The bot's computer is a page of its own: reachable for a bot, saying what the host's display
/// route says, with the switch it offers drawn as a form and the picture behind a route of its own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bots_computer_is_a_page_with_a_status_and_a_switch() {
    let (mut browser, _web, app, dir) = boot("bot-computer").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let page = browser.get("/app/bots/aria/computer").send().await.expect("computer");
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let body = page.text().await.expect("body");
    assert!(body.contains("This bot's desktop"), "the page names what it is: {body}");
    // The status line is the display route's own reading, so it is one of the three states the
    // apps' pane knows — never a fourth spelling invented here.
    assert!(
        body.contains("Running") || body.contains("Stopped") || body.contains("Not running"),
        "no status line on the computer page: {body}"
    );
    if body.contains("no display") {
        // A host whose image cannot run a screen: the refusal sentence, and no control that could
        // only fail.
        assert!(!body.contains("/computer/start"), "a Start button on a host with no display: {body}");
        assert!(!body.contains("<img class=\"screen\""), "a broken picture is drawn: {body}");
    } else {
        assert!(body.contains("action=\"/app/bots/aria/computer/start\""), "{body}");
        assert!(body.contains("name=\"_csrf\""), "the switch carries the session's token: {body}");
    }
    no_external_host("/app/bots/aria/computer", &body);
    no_duplicate_attributes("/app/bots/aria/computer", &body);

    // The picture route answers, and with no screen up it answers "no frame yet" in plain text —
    // never an HTML page inside an `<img>`.
    let frame = browser
        .get("/app/bots/aria/computer/frame")
        .send()
        .await
        .expect("frame");
    assert_eq!(frame.status(), reqwest::StatusCode::NOT_FOUND);
    assert_eq!(
        frame.headers()["content-type"],
        "text/plain; charset=utf-8",
        "an image route answers text or an image, nothing else"
    );

    // A bot that does not exist is the page's 404, not a redirect and not a panic.
    assert_eq!(
        browser.get("/app/bots/nobody/computer").send().await.expect("missing").status(),
        reqwest::StatusCode::NOT_FOUND
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// A press from a browser that is not the lease holder is refused with one sentence the page can
/// show. The refusal happens before any display call, so this is the same answer a host with no
/// screen gives — and never a silent no-op.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_web_press_without_the_lease_is_refused_with_a_sentence() {
    let (mut browser, _web, app, dir) = boot("bot-computer-input").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let response = browser
        .post("/app/bots/aria/computer/input")
        .header("content-type", "application/json")
        .body(
            serde_json::json!({ "_csrf": csrf, "kind": "pointer", "x": 10, "y": 12, "click": true })
                .to_string(),
        )
        .send()
        .await
        .expect("a press");
    assert_eq!(response.status(), reqwest::StatusCode::CONFLICT);
    let body: Value = response.json().await.expect("the refusal is JSON");
    let detail = body["detail"].as_str().expect("a sentence");
    assert!(
        detail.contains("Press Take over"),
        "the refusal says what to do next: {detail}"
    );

    // …and the CSRF token is still the gate in front of it.
    let stale = browser
        .post("/app/bots/aria/computer/input")
        .header("content-type", "application/json")
        .body(r#"{"_csrf":"wrong","kind":"pointer","x":1,"y":1}"#)
        .send()
        .await
        .expect("a stale press");
    assert_eq!(stale.status(), reqwest::StatusCode::FORBIDDEN);
    std::fs::remove_dir_all(&dir).ok();
}

/// The library lists the bot's harness home, shows a small text file, lists a binary without showing
/// it, and refuses a path that climbs out — with a sentence, not a quiet normalisation.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_library_lists_the_home_and_refuses_a_path_that_climbs() {
    let (mut browser, _web, app, dir) = boot("bot-library").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let home = dir.join("bots").join("aria").join("harness");
    std::fs::write(
        home.join("workspace").join("notes.md"),
        b"# notes\n\n**bold** and [site](https://example.com)\n\n| A | B |\n| --- | --- |\n| 1 | 2 |\n\n<script>alert(1)</script>\n",
    )
    .expect("notes");
    std::fs::write(home.join("workspace").join("plain.txt"), b"# not a heading\n")
        .expect("plain");
    std::fs::write(home.join("workspace").join("blob.bin"), [0u8, 1, 2]).expect("blob");
    browser.sign_in(&app).await;

    let body = browser
        .get("/app/bots/aria/library")
        .send()
        .await
        .expect("library")
        .text()
        .await
        .expect("body");
    assert!(body.contains("Read-only here"), "the page says it cannot write: {body}");
    assert!(body.contains("Files aria shared with you"), "the shared store is a section: {body}");
    assert!(body.contains("No files yet."), "an empty shared store is quiet: {body}");
    assert!(body.contains("workspace"), "the home's directories are rows: {body}");
    assert!(body.contains("binding.json"), "the home's files are rows: {body}");
    assert!(body.contains("directory"), "a row says which it is: {body}");
    no_external_host("/app/bots/aria/library", &body);
    no_duplicate_attributes("/app/bots/aria/library", &body);

    // The old global list is gone: the address sends the owner to the bots, where each Library
    // carries that bot's shared files.
    let old = browser
        .get("/app/files")
        .send()
        .await
        .expect("old files address");
    assert_eq!(old.status(), reqwest::StatusCode::SEE_OTHER, "the old list redirects");
    assert_eq!(old.headers().get("location").and_then(|v| v.to_str().ok()), Some("/app/bots"));

    // Into a directory, and onto a file.
    let inner = browser
        .get("/app/bots/aria/library?path=workspace")
        .send()
        .await
        .expect("directory")
        .text()
        .await
        .expect("body");
    assert!(inner.contains("notes.md") && inner.contains("blob.bin"), "{inner}");
    assert!(inner.contains("path=workspace"), "the breadcrumb stays inside the home: {inner}");

    let markdown = browser
        .get("/app/bots/aria/library?path=workspace/notes.md")
        .send()
        .await
        .expect("file")
        .text()
        .await
        .expect("body");
    assert!(markdown.contains("class=\"file-markdown\""), "Markdown is formatted: {markdown}");
    assert!(markdown.contains("<h1 class=\"md-heading\">notes</h1>"), "{markdown}");
    assert!(markdown.contains("<strong>bold</strong>"), "{markdown}");
    assert!(markdown.contains("href=\"https://example.com\""), "{markdown}");
    assert!(markdown.contains("<table>"), "a pipe table is drawn: {markdown}");
    assert!(
        markdown.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "a README cannot inject markup: {markdown}"
    );
    assert!(!markdown.contains("<script>alert(1)</script>"), "{markdown}");

    let text = browser
        .get("/app/bots/aria/library?path=workspace/plain.txt")
        .send()
        .await
        .expect("plain text")
        .text()
        .await
        .expect("body");
    assert!(text.contains("class=\"file-preview\""), "ordinary text stays source: {text}");
    assert!(text.contains("# not a heading"), "{text}");
    assert!(!text.contains("class=\"file-markdown\""), "{text}");

    let binary = browser
        .get("/app/bots/aria/library?path=workspace/blob.bin")
        .send()
        .await
        .expect("binary")
        .text()
        .await
        .expect("body");
    assert!(binary.contains("not text"), "a binary is named, not shown: {binary}");
    assert!(!binary.contains("class=\"file-preview\""), "{binary}");

    // The rule: a `..` is refused with a sentence. Not folded away, not followed.
    for (path, expected) in [
        ("..", "refused"),
        ("../etc/passwd", "refused"),
        ("workspace/../..", "refused"),
        // Percent-encoded dots are the same `..` once the query is decoded.
        ("%2e%2e", "refused"),
        ("/etc/passwd", "starts at"),
    ] {
        let refused = browser
            .get(&format!("/app/bots/aria/library?path={path}"))
            .send()
            .await
            .expect("refusal");
        assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST, "{path}");
        let body = refused.text().await.expect("body");
        assert!(body.contains(expected), "{path} must say why: {body}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// A PDF is previewed inline only when the Library can prove all four things: the request has the
/// Library's session, the path is a validated bot-relative name, the name ends in `.pdf`, and the
/// bytes begin like a PDF. Anything else is a refusal, not an active document on this origin; an
/// oversize PDF is not read at all.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_library_serves_a_pdf_inline_only_after_the_same_guards_as_the_listing() {
    let (mut browser, _web, app, dir) = boot("bot-library-pdf").await;
    seed_user(&app);
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let home = dir.join("bots").join("aria").join("harness");
    std::fs::write(
        home.join("workspace").join("report.pdf"),
        b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\ntrailer\n<< >>\n%%EOF\n",
    )
    .expect("pdf");
    std::fs::write(
        home.join("workspace").join("fake.pdf"),
        b"<!doctype html><!-- %PDF-1.4 --><script>alert(1)</script>",
    )
    .expect("fake pdf");
    std::fs::write(home.join("workspace").join("notes.md"), b"# notes\n").expect("notes");
    {
        use std::io::Write as _;
        let mut huge = std::fs::File::create(home.join("workspace").join("huge.pdf")).expect("huge");
        huge.write_all(b"%PDF-1.4\n").expect("head");
        huge.set_len(24 * 1024 * 1024 + 1).expect("sparse");
    }

    // The route is not a second door: signed out, it goes to the login like the Library page.
    let anonymous = browser
        .get("/app/bots/aria/library/pdf?path=workspace/report.pdf")
        .send()
        .await
        .expect("anonymous pdf");
    assert_eq!(anonymous.status(), reqwest::StatusCode::SEE_OTHER);
    assert!(anonymous.headers()["location"].to_str().unwrap().starts_with("/app/login"));

    browser.sign_in(&app).await;

    let page = browser
        .get("/app/bots/aria/library?path=workspace/report.pdf")
        .send()
        .await
        .expect("pdf page")
        .text()
        .await
        .expect("body");
    assert!(page.contains("class=\"file-pdf\""), "a PDF gets the viewer: {page}");
    assert!(
        page.contains("/app/bots/aria/library/pdf?path=workspace%2Freport.pdf"),
        "the frame is a bot-relative route, not a filesystem path: {page}"
    );
    assert!(!page.contains(&home.display().to_string()), "{page}");

    let served = browser
        .get("/app/bots/aria/library/pdf?path=workspace/report.pdf")
        .send()
        .await
        .expect("pdf bytes");
    assert_eq!(served.status(), reqwest::StatusCode::OK);
    assert_eq!(served.headers()["content-type"], "application/pdf");
    assert_eq!(served.headers()["x-content-type-options"], "nosniff");
    assert_eq!(served.headers()["x-frame-options"], "SAMEORIGIN");
    assert!(
        served.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'self'"),
        "the PDF admits the Library's own frame, not anyone else's: {:?}",
        served.headers()["content-security-policy"]
    );
    assert!(
        served.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("inline;"),
        "the browser reads it in place: {:?}",
        served.headers()["content-disposition"]
    );
    assert!(served.bytes().await.expect("bytes").starts_with(b"%PDF-"));

    // An HTML page renamed `.pdf` is refused: a fixed type alone is not proof.
    let fake = browser
        .get("/app/bots/aria/library/pdf?path=workspace/fake.pdf")
        .send()
        .await
        .expect("fake pdf");
    assert_eq!(fake.status(), reqwest::StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let fake_body = fake.text().await.expect("body");
    assert!(fake_body.contains("does not look like a PDF"), "{fake_body}");
    assert!(!fake_body.contains("<script>alert(1)</script>"), "{fake_body}");

    // Only the explicit `.pdf` name is served; a text file cannot become a document here.
    let not_pdf = browser
        .get("/app/bots/aria/library/pdf?path=workspace/notes.md")
        .send()
        .await
        .expect("not pdf");
    assert_eq!(not_pdf.status(), reqwest::StatusCode::UNSUPPORTED_MEDIA_TYPE);

    // An oversize PDF is refused before its bytes are read, and the page says why instead of
    // drawing a viewer for it.
    let huge_page = browser
        .get("/app/bots/aria/library?path=workspace/huge.pdf")
        .send()
        .await
        .expect("huge page")
        .text()
        .await
        .expect("body");
    assert!(huge_page.contains("Too large to preview"), "{huge_page}");
    assert!(!huge_page.contains("class=\"file-pdf\""), "{huge_page}");
    let huge = browser
        .get("/app/bots/aria/library/pdf?path=workspace/huge.pdf")
        .send()
        .await
        .expect("huge pdf");
    assert_eq!(huge.status(), reqwest::StatusCode::PAYLOAD_TOO_LARGE);

    // The PDF route uses the listing's walk: traversal is a sentence, never a path.
    for path in ["..", "../report.pdf", "workspace/../../report.pdf", "/etc/passwd"] {
        let refused = browser
            .get(&format!("/app/bots/aria/library/pdf?path={path}"))
            .send()
            .await
            .expect("refusal");
        assert_eq!(refused.status(), reqwest::StatusCode::BAD_REQUEST, "{path}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Settings is the host's page; both rows are bot-scoped, so they open the first bot in the rail and
/// say which one — and the bot panel links that bot's own pages instead of drawing a dead badge.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_links_the_computer_and_the_library_instead_of_disabling_them() {
    let (mut browser, _web, _app, dir) = boot_fresh("settings-bot-pages").await;
    // A bot has to exist for the rows to have somewhere to go.
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let response = run_wizard(&mut browser, "mo", "studio", "lan").await;
    browser.cookie = Some(session_cookie(&response));
    let body = browser.get("/app/settings").send().await.expect("settings").text().await.expect("body");

    for page in ["computer", "library", "skills", "mcp"] {
        assert!(
            body.contains(&format!("href=\"/app/bots/aria/{page}\"")),
            "Settings does not link `{page}`: {body}"
        );
    }
    // Four bot-scoped rows, and each says which bot it opens: computer, library, skills, MCP.
    assert_eq!(
        body.matches(" Opens `aria`.").count(),
        4,
        "a bot-scoped row does not name the bot it opens: {body}"
    );
    // The rows that used to be dashed badges: the words are gone, and so is the badge.
    assert!(!body.contains("Computer control needs the native shell"), "{body}");
    assert!(!body.contains("the browser cannot open a bot's desktop"), "{body}");
    for label in ["Computer", "Library"] {
        let row = format!("class=\"settings-label\">{label}<");
        assert!(body.contains(&row), "the Mac's `{label}` pane lost its row: {body}");
    }
    no_duplicate_attributes("/app/settings", &body);

    // The pane reached from a bot links that bot's own pages.
    let panel = browser
        .get("/app/bots/aria/panel")
        .send()
        .await
        .expect("panel")
        .text()
        .await
        .expect("body");
    for page in ["computer", "library"] {
        assert!(
            panel.contains(&format!("href=\"/app/bots/aria/{page}\"")),
            "the panel's `{page}` row is not a link: {panel}"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

// ---------------------------------------------------------------------------------------------
// The five BOTS settings: defaults, categories, routines, skills, MCP
// ---------------------------------------------------------------------------------------------

/// `GET /app/defaults` edits the one default the host really keeps — the soul a new bot is seeded
/// with — and the save is the same document `PUT /v1/bot-defaults/soul` writes. Persona and memory
/// are per bot, so the page names where they live instead of drawing a form that writes nowhere.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_defaults_page_saves_the_soul_a_new_bot_starts_from() {
    let (mut browser, _web, app, dir) = boot("web-defaults").await;
    let csrf = browser.sign_in(&app).await;

    let page = browser.get("/app/defaults").send().await.expect("defaults");
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let body = page.text().await.expect("body");
    assert!(body.contains("Default soul"), "the row names the default: {body}");
    assert!(body.contains("Nothing saved yet"), "an empty default says so: {body}");
    assert!(body.contains("action=\"/app/defaults/soul\""), "{body}");
    assert!(body.contains("Persona") && body.contains("Memory"), "the per-bot rows are named: {body}");
    assert!(
        body.contains("per bot") || body.contains("one bot's"),
        "the page says persona and memory are per bot: {body}"
    );
    no_external_host("/app/defaults", &body);
    no_duplicate_attributes("/app/defaults", &body);

    let saved = browser
        .post("/app/defaults/soul")
        .form(&[("_csrf", csrf.as_str()), ("text", "You are Nova. Be brief.")])
        .send()
        .await
        .expect("save");
    assert_eq!(saved.status(), reqwest::StatusCode::SEE_OTHER, "a save redirects back");

    // The document the Mac's pane reads now holds it, and a new bot would be seeded from it.
    assert_eq!(
        crate::bridge_routes::default_soul(&dir).as_deref(),
        Some("You are Nova. Be brief."),
        "the saved default is the one a create seeds"
    );
    let after = browser.get("/app/defaults").send().await.expect("after").text().await.expect("body");
    assert!(after.contains("You are Nova. Be brief."), "the field shows what was saved: {after}");
    assert!(after.contains("Saved"), "the redirect carries the sentence: {after}");

    // A blank save clears it — "no default" is a real state, not an empty document.
    let cleared = browser
        .post("/app/defaults/soul")
        .form(&[("_csrf", csrf.as_str()), ("text", "   ")])
        .send()
        .await
        .expect("clear");
    assert_eq!(cleared.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(
        crate::bridge_routes::default_soul(&dir),
        None,
        "a blank save clears the owner's default, so a new bot seeds no soul"
    );

    // The ceiling `seed_soul` applies is refused here, where the owner can still see the text.
    let huge = "x".repeat(crate::instructions::MAX_DOCUMENT_BYTES + 1);
    let refused = browser
        .post("/app/defaults/soul")
        .form(&[("_csrf", csrf.as_str()), ("text", huge.as_str())])
        .send()
        .await
        .expect("too big");
    assert_eq!(refused.status(), reqwest::StatusCode::SEE_OTHER);
    let location = refused.headers()["location"].to_str().unwrap().to_string();
    assert!(location.contains("error="), "an oversized soul is a sentence: {location}");
    assert_eq!(
        crate::bridge_routes::default_soul(&dir),
        None,
        "an oversized soul was not stored, so no default answers"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The categories page is the file's four verbs in a browser: create, rename, reorder one slot at a
/// time, delete — and a deleted group's bots fall back to Uncategorized rather than disappearing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_categories_page_creates_renames_moves_and_deletes() {
    let (mut browser, _web, app, dir) = boot("web-categories").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let page = browser.get("/app/categories").send().await.expect("categories");
    assert_eq!(page.status(), reqwest::StatusCode::OK);
    let body = page.text().await.expect("body");
    assert!(body.contains("No groups yet"), "an empty host says so: {body}");
    assert!(body.contains("action=\"/app/categories\""), "{body}");
    no_external_host("/app/categories", &body);
    no_duplicate_attributes("/app/categories", &body);

    for name in ["work", "lab"] {
        let made = browser
            .post("/app/categories")
            .form(&[("_csrf", csrf.as_str()), ("name", name)])
            .send()
            .await
            .expect("create");
        assert_eq!(made.status(), reqwest::StatusCode::SEE_OTHER, "{name} was not created");
    }
    let document = browser.get("/app/categories").send().await.expect("after").text().await.expect("body");
    assert!(document.contains("work") && document.contains("lab"), "{document}");
    assert!(document.contains("action=\"/app/categories/move\""), "the move control is there: {document}");

    // Move `lab` up: the arrangement is the file's, whole.
    browser
        .post("/app/categories/move")
        .form(&[("_csrf", csrf.as_str()), ("name", "lab"), ("direction", "up")])
        .send()
        .await
        .expect("move");
    let arranged: Vec<String> = crate::categories::read(&dir)
        .expect("read")
        .arranged()
        .iter()
        .map(|category| category.name.clone())
        .collect();
    assert_eq!(arranged, vec!["lab", "work"], "the move rewrote the order");

    // Rename, and put the bot in it through the bot's own field (the panel's route).
    browser
        .post("/app/categories/rename")
        .form(&[("_csrf", csrf.as_str()), ("from", "lab"), ("to", "Lab")])
        .send()
        .await
        .expect("rename");
    crate::categories::assign(&dir, "aria", Some("Lab")).expect("assign");
    let page = browser.get("/app/categories").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("Lab") && page.contains("aria"), "the group names its bot: {page}");

    browser
        .post("/app/categories/delete")
        .form(&[("_csrf", csrf.as_str()), ("name", "Lab")])
        .send()
        .await
        .expect("delete");
    let after = crate::categories::read(&dir).expect("read");
    assert!(after.categories.iter().all(|category| category.name != "Lab"));
    assert_eq!(after.category_of("aria"), None, "its bot is Uncategorized, not deleted");
    assert!(crate::harness::binding::has_binding_file(&dir, "aria"), "the bot still exists");
    std::fs::remove_dir_all(&dir).ok();
}

/// On a host whose engine owns the groups the page is one sentence, and a form post is refused with
/// the same sentence — nothing is written for a host that answers `501 engine_only`.

/// The routines page adds, edits, pauses and deletes through `routines_host`'s own handlers, and says
/// plainly that a routine fires only while the host is up.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_routines_page_adds_edits_pauses_and_deletes() {
    let (mut browser, _web, app, dir) = boot("web-routines").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let body = browser.get("/app/routines").send().await.expect("routines").text().await.expect("body");
    assert_eq!(
        body.contains("No routines on this host yet"), true,
        "an empty host says so: {body}"
    );
    assert!(body.contains("only fires while this host is up"), "the warning is on the page: {body}");
    assert!(body.contains("action=\"/app/routines\""), "{body}");
    no_external_host("/app/routines", &body);
    no_duplicate_attributes("/app/routines", &body);

    let made = browser
        .post("/app/routines")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("bot", "aria"),
            ("prompt", "summarise the morning"),
            ("schedule", "daily at 09:00"),
            ("timezone", "UTC"),
            ("name", "Morning"),
        ])
        .send()
        .await
        .expect("create");
    assert_eq!(made.status(), reqwest::StatusCode::SEE_OTHER);
    let rows = app.routines_host.snapshot();
    assert_eq!(rows.len(), 1, "the routine reached the host's store");
    assert_eq!(rows[0].bot, "aria");
    assert_eq!(rows[0].prompt, "summarise the morning");
    assert!(rows[0].enabled, "a routine added without `start paused` is on");
    let id = rows[0].id.clone();

    let page = browser.get("/app/routines").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("Morning"), "{page}");
    assert!(page.contains("daily at 09:00"), "{page}");
    assert!(page.contains("summarise the morning"), "the prompt is drawn: {page}");
    assert!(page.contains("action=\"/app/routines/update\""), "{page}");
    assert!(page.contains("action=\"/app/routines/toggle\""), "{page}");

    // The per-bot page draws the same routine and fixes the bot.
    let per_bot = browser
        .get("/app/bots/aria/routines")
        .send()
        .await
        .expect("bot routines")
        .text()
        .await
        .expect("body");
    assert!(per_bot.contains("Morning"), "{per_bot}");
    assert!(per_bot.contains("action=\"/app/bots/aria/routines\""), "{per_bot}");
    assert!(!per_bot.contains("<select name=\"bot\""), "the bot is fixed by the address: {per_bot}");

    // Edit: a new prompt and a new schedule, saved through `patch_routine`.
    browser
        .post("/app/routines/update")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("id", id.as_str()),
            ("name", "Morning"),
            ("prompt", "summarise the whole day"),
            ("schedule", "every 15 minutes"),
            ("timezone", ""),
            ("next", "/app/bots/aria/routines"),
        ])
        .send()
        .await
        .expect("update");
    let edited = app.routines_host.snapshot()[0].clone();
    assert_eq!(edited.prompt, "summarise the whole day");
    assert_eq!(edited.schedule, "every 15 minutes");
    assert_eq!(edited.timezone, None, "an empty zone is this host's clock");

    // Pause, then read it back as paused — the host's own word for "off".
    browser
        .post("/app/routines/toggle")
        .form(&[("_csrf", csrf.as_str()), ("id", id.as_str()), ("enabled", "false")])
        .send()
        .await
        .expect("pause");
    assert!(!app.routines_host.snapshot()[0].enabled, "pausing reached the store");

    // A refused prompt is the host's sentence, drawn on the page the form came from.
    let refused = browser
        .post("/app/routines/update")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("id", id.as_str()),
            ("name", "Morning"),
            ("prompt", "   "),
            ("schedule", "daily at 09:00"),
            ("timezone", ""),
        ])
        .send()
        .await
        .expect("refuse");
    assert_eq!(refused.status(), reqwest::StatusCode::SEE_OTHER);
    let location = refused.headers()["location"].to_str().unwrap().to_string();
    assert!(location.contains("error="), "an empty prompt is refused with a sentence: {location}");
    assert!(
        location.contains("prompt%20is%20required") || location.contains("a+prompt+is+required"),
        "the refusal is the host's own sentence: {location}"
    );
    // …and the routine it was about is untouched.
    assert_eq!(app.routines_host.snapshot()[0].prompt, "summarise the whole day");

    browser
        .post("/app/routines/delete")
        .form(&[("_csrf", csrf.as_str()), ("id", id.as_str())])
        .send()
        .await
        .expect("delete");
    assert!(app.routines_host.snapshot().is_empty(), "the routine is gone");
    std::fs::remove_dir_all(&dir).ok();
}

/// The skills page installs a bundled skill into the bot's own folder, calls it read-only once it is
/// there, and removes a skill the owner added — never a bundled one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_skills_page_installs_a_bundled_skill_and_removes_only_an_owners() {
    let (mut browser, _web, app, dir) = boot("web-skills").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria/skills").send().await.expect("skills").text().await.expect("body");
    assert!(body.contains("no skills of its own yet"), "an empty bot says so: {body}");
    assert!(body.contains("read-only"), "the rule about bundled skills is stated: {body}");
    assert!(body.contains("action=\"/app/bots/aria/skills/install\""), "{body}");
    no_external_host("/app/bots/aria/skills", &body);
    no_duplicate_attributes("/app/bots/aria/skills", &body);

    // Install one of the bundled ones: the write lands in the directory this driver reads. A
    // template that runs the local-computer CLI would be refused on this host (it has no
    // `bin/local_computer.py`), so the test takes one that only names its siblings.
    let name = crate::skills::BUNDLED_SKILLS
        .iter()
        .find(|skill| !crate::skills::needs_cli(skill))
        .map(|skill| skill.name)
        .expect("a bundled skill that needs no CLI");
    let installed = browser
        .post("/app/bots/aria/skills/install")
        .form(&[("_csrf", csrf.as_str()), ("name", name)])
        .send()
        .await
        .expect("install");
    assert_eq!(installed.status(), reqwest::StatusCode::SEE_OTHER);
    let root = crate::skills::harness_skills_root(&dir, "aria");
    assert!(root.join(name).join("SKILL.md").is_file(), "the bundled skill was not written");

    let after = browser.get("/app/bots/aria/skills").send().await.expect("page").text().await.expect("body");
    assert!(after.contains(name), "{after}");
    assert!(after.contains("Bundled · read-only"), "a bundled skill says it is read-only: {after}");
    assert!(
        !after.contains(&format!("action=\"/app/bots/aria/skills/remove\"")),
        "a bundled skill must not offer a Remove: {after}"
    );

    // Removing it is refused with the reason, and the file stays.
    let refused = browser
        .post("/app/bots/aria/skills/remove")
        .form(&[("_csrf", csrf.as_str()), ("name", name)])
        .send()
        .await
        .expect("remove bundled");
    assert_eq!(refused.status(), reqwest::StatusCode::SEE_OTHER);
    assert!(
        refused.headers()["location"].to_str().unwrap().contains("error="),
        "a bundled removal is a sentence, not a silent success"
    );
    assert!(root.join(name).join("SKILL.md").is_file(), "a bundled skill was deleted");

    // A skill the owner added is theirs: it appears, and Remove really removes it.
    let mine = root.join("mine");
    std::fs::create_dir_all(&mine).expect("skill dir");
    std::fs::write(mine.join("SKILL.md"), "---\nname: mine\ndescription: a private one\n---\n").expect("skill");
    let with_mine = browser.get("/app/bots/aria/skills").send().await.expect("page").text().await.expect("body");
    assert!(with_mine.contains("mine") && with_mine.contains("a private one"), "{with_mine}");
    assert!(with_mine.contains("action=\"/app/bots/aria/skills/remove\""), "{with_mine}");

    let removed = browser
        .post("/app/bots/aria/skills/remove")
        .form(&[("_csrf", csrf.as_str()), ("name", "mine")])
        .send()
        .await
        .expect("remove");
    assert_eq!(removed.status(), reqwest::StatusCode::SEE_OTHER);
    assert!(!mine.exists(), "the owner's skill was not removed");
    std::fs::remove_dir_all(&dir).ok();
}

/// The MCP page lists, adds and removes one server through `bot_mcp`'s handlers, and never draws a
/// credential value it was given.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mcp_page_adds_a_server_and_removes_it_without_echoing_a_secret() {
    let (mut browser, _web, app, dir) = boot("web-mcp").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in(&app).await;

    let body = browser.get("/app/bots/aria/mcp").send().await.expect("mcp").text().await.expect("body");
    assert!(body.contains("No MCP servers are configured"), "an empty bot says so: {body}");
    assert!(body.contains("action=\"/app/bots/aria/mcp/add\""), "{body}");
    assert!(body.contains("never shown again"), "the write-only rule is stated: {body}");
    no_external_host("/app/bots/aria/mcp", &body);
    no_duplicate_attributes("/app/bots/aria/mcp", &body);

    let added = browser
        .post("/app/bots/aria/mcp/add")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("name", "files"),
            ("transport", "stdio"),
            ("command", "npx"),
            ("args", "-y server-filesystem"),
            ("env", "TOKEN=sk-marker\nROOT_DIR=/srv"),
            ("headers", ""),
        ])
        .send()
        .await
        .expect("add");
    assert_eq!(added.status(), reqwest::StatusCode::SEE_OTHER);

    let file = crate::harness::binding::harness_home(&dir, "aria").join(crate::bot_mcp::SERVERS_FILE);
    let stored = std::fs::read_to_string(&file).expect("the file");
    assert!(stored.contains("sk-marker"), "the value reached the file: {stored}");

    let page = browser.get("/app/bots/aria/mcp").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("files") && page.contains("npx"), "{page}");
    assert!(page.contains("holds ROOT_DIR, TOKEN"), "the keys are named: {page}");
    assert!(!page.contains("sk-marker"), "a listing carried a credential: {page}");
    assert!(!page.contains("/srv"), "a listing carried a value: {page}");
    assert!(page.contains("action=\"/app/bots/aria/mcp/remove\""), "{page}");

    let removed = browser
        .post("/app/bots/aria/mcp/remove")
        .form(&[("_csrf", csrf.as_str()), ("name", "files")])
        .send()
        .await
        .expect("remove");
    assert_eq!(removed.status(), reqwest::StatusCode::SEE_OTHER);
    let after = std::fs::read_to_string(&file).expect("the file");
    assert_eq!(after, serde_json::json!({ "servers": [] }).to_string(), "the entry is gone: {after}");
    std::fs::remove_dir_all(&dir).ok();
}

/// The five pages refuse a form without the session's token, and write nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_bots_settings_pages_refuse_a_form_without_the_token() {
    let (mut browser, _web, app, dir) = boot("web-bots-csrf").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in(&app).await;

    let cases: [(&str, Vec<(&str, &str)>); 6] = [
        ("/app/defaults/soul", vec![("text", "You are Nova.")]),
        ("/app/categories", vec![("name", "work")]),
        ("/app/categories/delete", vec![("name", "work")]),
        ("/app/routines", vec![("bot", "aria"), ("prompt", "x"), ("schedule", "daily at 09:00")]),
        ("/app/bots/aria/skills/install", vec![("name", crate::skills::SKILL_NAME)]),
        ("/app/bots/aria/mcp/add", vec![("name", "files"), ("command", "npx")]),
    ];
    for (path, fields) in cases {
        let response = browser.post(path).form(&fields).send().await.expect(path);
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN, "{path} without _csrf");
        let mut wrong = fields.clone();
        wrong.push(("_csrf", "not-the-token"));
        let response = browser.post(path).form(&wrong).send().await.expect(path);
        assert_eq!(response.status(), reqwest::StatusCode::FORBIDDEN, "{path} with a wrong _csrf");
    }
    // Nothing was written by any of them, so no owner default exists to seed a new bot from.
    assert_eq!(crate::bridge_routes::default_soul(&dir), None);
    assert!(!crate::categories::path(&dir).exists());
    assert!(app.routines_host.snapshot().is_empty());
    assert!(!crate::skills::harness_skills_root(&dir, "aria").join(crate::skills::SKILL_NAME).exists());
    assert!(!crate::harness::binding::harness_home(&dir, "aria").join(crate::bot_mcp::SERVERS_FILE).exists());
    std::fs::remove_dir_all(&dir).ok();
}
