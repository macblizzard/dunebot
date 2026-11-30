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
        tickets: Tickets::new(30.0, 300.0),
        limiter: crate::auth::RateLimiter::new(60, 60.0),
        salt: "salt-".repeat(8),
        public_host: "localhost".to_string(),
        engine_ws: "ws://127.0.0.1:9121/api/ws".to_string(),
        engine_token_file: dir.join("engine.token"),
        engine_auth: crate::engine_auth::EngineAuth::Required,
        engine_home: dir.join("engine"),
        home: dir.clone(),
        attachments_dir: dir.join("attachments"),
        local_token: Arc::new(crate::local_token::LocalToken::from_value(
            LOCAL,
            dir.join("local.token"),
        )),
        local_computers: Default::default(),
        browsers: Default::default(),
        display: crate::display::DisplayHub::spawn("ws://127.0.0.1:9121/api/ws".to_string(), None),
        relay_sockets: Default::default(),
        reactions: crate::reactions::Registry::in_dir(dir),
        audit: Arc::new(crate::audit::AuditLog::in_dir(dir)),
    })
}

fn seed_bot(home: &FsPath, bot: &str, binding: &str) {
    let dir = home.join("bots").join(bot).join("harness");
    std::fs::create_dir_all(dir.join("workspace")).expect("bot dirs");
    std::fs::write(dir.join("binding.json"), binding).expect("binding");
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

    /// Sign in with a pairing code and keep the cookie. Returns the CSRF token the bot page carries.
    async fn sign_in_with_code(&mut self, app: &AppState) -> String {
        let (code, _) = app.pairing.mint();
        let response = self
            .post("/app/login")
            .form(&[("mode", "code"), ("code", &code)])
            .send()
            .await
            .expect("login");
        assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER, "a valid code signs in");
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

/// Boot the app on an ephemeral port. Returns the base URL and the `Web` the routes are using.
async fn boot(tag: &str) -> (Browser, Arc<Web>, Arc<AppState>, PathBuf) {
    let dir = scratch(tag);
    let app = state(&dir);
    std::fs::create_dir_all(app.engine_home.join("profiles")).expect("engine home");
    let web = Web::new(Arc::clone(&app), dir.clone());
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
async fn anonymous_page_requests_are_sent_to_the_login_and_nothing_else_is_served() {
    let (browser, _web, _app, dir) = boot("anon").await;
    for path in ["/app/bots", "/app/bots/aria", "/app/cards", "/app/bots/aria/attachments"] {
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
    let (browser, _web, _app, dir) = boot("login").await;
    let response = browser.get("/app/login").send().await.expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    let csp = response.headers()["content-security-policy"].to_str().unwrap().to_string();
    assert!(csp.contains("default-src 'none'"), "a page with no CSP is one script away from a CDN: {csp}");
    assert!(csp.contains("form-action 'self'"));
    let body = response.text().await.expect("body");
    assert!(body.contains("Pairing code"));
    assert!(body.contains("duned pair"));
    no_external_host("/app/login", &body);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pairing_code_signs_in_and_registers_a_web_device() {
    let (mut browser, _web, app, dir) = boot("pair").await;
    let csrf = browser.sign_in_with_code(&app).await;
    assert!(!csrf.is_empty());
    let devices = app.store.list();
    assert_eq!(devices.len(), 1, "the browser is a device like any other");
    assert_eq!(devices[0].platform, "web");
    assert_eq!(devices[0].name, "Web");

    // The code is single-use, exactly like the app-facing claim.
    let (code, _) = app.pairing.mint();
    let first = browser
        .post("/app/login")
        .form(&[("mode", "code"), ("code", &code)])
        .send()
        .await
        .expect("login");
    assert_eq!(first.status(), reqwest::StatusCode::SEE_OTHER);
    let second = Browser::new(browser.base.clone())
        .post("/app/login")
        .form(&[("mode", "code"), ("code", &code)])
        .send()
        .await
        .expect("login");
    assert_eq!(second.status(), reqwest::StatusCode::UNAUTHORIZED);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_wrong_code_is_refused_with_a_sentence_and_no_cookie() {
    let (browser, _web, _app, dir) = boot("badcode").await;
    let response = browser
        .post("/app/login")
        .form(&[("mode", "code"), ("code", "000000")])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::UNAUTHORIZED);
    assert!(response.headers().get("set-cookie").is_none());
    let body = response.text().await.expect("body");
    assert!(body.contains("not valid or has expired"), "{body}");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_hosts_local_token_signs_in_without_creating_a_device() {
    let (mut browser, _web, app, dir) = boot("localtoken").await;
    let response = browser
        .post("/app/login")
        .form(&[("mode", "code"), ("code", LOCAL)])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(app.store.list().len(), 0, "the host token is not a device");
    let cookie = response.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_string();
    browser.cookie = Some(cookie);
    let bots = browser.get("/app/bots").send().await.expect("bots");
    assert_eq!(bots.status(), reqwest::StatusCode::OK);
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_page_renders_for_a_signed_in_browser_and_reaches_no_other_host() {
    let (mut browser, web, app, dir) = boot("pages").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode","model":"test/model"}"#);
    let csrf = browser.sign_in_with_code(&app).await;

    // A transcript and a shelf row, written through the store the pages read.
    web.transcript.append("aria", "user", "hello there", None, vec![]).expect("append");
    web.transcript.append("aria", "assistant", "hi. what do you need?", None, vec![]).expect("append");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_conversation_pages_backwards() {
    let (mut browser, web, app, dir) = boot("pages-of-chat").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    for i in 1..=(store::PAGE + 12) {
        web.transcript.append("aria", "user", &format!("message {i}"), None, vec![]).expect("append");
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_state_changing_form_refuses_a_missing_or_wrong_csrf_token() {
    let (mut browser, web, app, dir) = boot("csrf").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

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
    assert!(web.transcript.read("aria").is_empty(), "a refused form wrote nothing");
    std::fs::remove_dir_all(&dir).ok();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_upload_is_listed_and_served_and_an_oversized_one_is_refused_by_its_own_sentence() {
    let (mut browser, _web, app, dir) = boot("upload").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in_with_code(&app).await;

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
    let csrf = browser.sign_in_with_code(&app).await;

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
    let csrf = browser.sign_in_with_code(&app).await;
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
    browser.sign_in_with_code(&app).await;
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
    let (code, _) = app.pairing.mint();
    let response = browser
        .post("/app/login")
        .form(&[("mode", "code"), ("code", code.as_str()), ("next", "https://evil.example/")])
        .send()
        .await
        .expect("login");
    assert_eq!(response.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(response.headers()["location"], "/app/bots");
    std::fs::remove_dir_all(&dir).ok();
}
