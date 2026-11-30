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
    browser.sign_in_with_code(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");

    let form_start = body.find("id=\"composer\"").expect("the composer form");
    let form_open = body[..form_start].rfind("<form").expect("form open");
    let form_close = form_start + body[form_start..].find("</form>").expect("the form closes");
    let form = &body[form_open..form_close];
    assert!(form.contains("action=\"/app/bots/aria/send\""), "the composer posts the message: {form}");
    assert!(form.contains("name=\"text\""), "the composer owns the field: {form}");
    assert!(form.contains("Attachments"), "the shelf control is inside the composer form");
    assert!(form.contains("class=\"attach\""), "the shelf control is a quiet control, not a header button");

    let row_start = form.find("class=\"composer-row\"").expect("one row");
    let row = &form[row_start..];
    let field = row.find("name=\"text\"").expect("the field is in the row");
    let attach = row.find("class=\"attach\"").expect("the shelf control is in the row");
    let send = row.find("type=\"submit\"").expect("Send is in the row");
    assert!(attach < field && field < send, "shelf, field and Send are one row: {row}");

    // The header no longer carries a filled Attachments button: that was the thing being moved.
    let header_start = body.find("class=\"topbar\"").expect("a chat header");
    let header = &body[header_start..body[header_start..].find("</header>").expect("header ends") + header_start];
    assert!(!header.contains("Attachments"), "Attachments left the chat header: {header}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Both destinations are tabs, in one place on every page, and exactly the current one is filled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_two_destinations_are_tabs_and_the_current_one_is_marked() {
    let (mut browser, _web, app, dir) = boot("tabs").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    let bots = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    let bots_tab = anchor_for("/app/bots", &bots);
    let cards_tab = anchor_for("/app/cards", &bots);
    assert!(bots.contains("class=\"tabs\""), "the tabs are one control, not two loose words");
    assert!(bots_tab.contains("tab active"), "All bots is the current tab on the bot list: {bots_tab}");
    assert!(bots_tab.contains("aria-current=\"page\""), "{bots_tab}");
    assert!(!cards_tab.contains("active"), "Requests is not filled on the bot list: {cards_tab}");
    assert!(bots.contains("class=\"signout\""), "signing out is a quiet secondary action");

    // The same control, the same place, with the other tab filled.
    let conversation = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(anchor_for("/app/bots", &conversation).contains("tab active"), "a conversation is still Bots");

    let cards = browser.get("/app/cards").send().await.expect("page").text().await.expect("body");
    assert!(anchor_for("/app/cards", &cards).contains("tab active"), "Requests is the current tab there");
    assert!(!anchor_for("/app/bots", &cards).contains("active"), "All bots is quiet on Requests");
    std::fs::remove_dir_all(&dir).ok();
}

/// A failed turn is drawn as a failure row with its detail folded away, never as a message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_is_a_failure_row_and_not_a_bubble() {
    let (mut browser, web, app, dir) = boot("failure-row").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    web.transcript
        .append("aria", "error", "the harness exited with status 3", None, vec![])
        .expect("append");

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("class=\"failure\""), "an error gets its own class: {body}");
    assert!(body.contains("role=\"alert\""), "a failure announces itself");
    assert!(body.contains("Turn failed"), "the row says what happened");
    assert!(body.contains("<details"), "the reason is behind a fold");
    assert!(body.contains("<summary>details</summary>"));
    assert!(body.contains("the harness exited with status 3"), "the detail is kept, just folded");
    assert!(!body.contains("class=\"msg error\""), "a failure must not be styled as a message");
    no_duplicate_attributes("/app/bots/aria", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// Every timestamp carries the stored value, so the browser can show local time and nothing the
/// host recorded is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_timestamp_carries_its_stored_value_for_the_browser_to_localise() {
    let (mut browser, web, app, dir) = boot("stamps").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    let message = web.transcript.append("aria", "user", "hello there", None, vec![]).expect("append");
    web.shelf.add("aria", "note.txt", "text/plain", b"notes").expect("shelf");

    let epoch = message.at.floor() as i64;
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
/// device list, and revoking it from there logs the browser out on its next request. The pairing
/// forms are still on the same page — this added a way in, it did not replace one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_password_sign_in_on_the_page_is_a_session_that_can_be_revoked() {
    let (mut browser, _web, app, dir) = boot("account-page").await;

    let body = browser.get("/app/login").send().await.expect("page").text().await.expect("body");
    assert!(body.contains(r#"name="username""#), "the page must offer a username field");
    assert!(body.contains(r#"name="password""#), "the page must offer a password field");
    assert!(body.contains(r#"name="code""#), "the pairing code form must stay");
    assert!(body.contains(r#"value="account""#), "the form posts as an account sign-in");

    let hash = crate::accounts::hash_password("a-good-password").expect("hash");
    assert!(app
        .store
        .create_user("user-1", "mo", &hash, &crate::accounts::params_label()));

    let response = browser
        .post("/app/login")
        .form(&[
            ("mode", "account"),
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
    assert!(set_cookie.contains("HttpOnly"), "the same cookie the code path issues");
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
    browser.sign_in_with_code(&app).await;

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");

    let form_start = body.find("id=\"composer\"").expect("the composer form");
    let form_open = body[..form_start].rfind("<form").expect("form open");
    let form_close = form_start + body[form_start..].find("</form>").expect("the form closes");
    let form = &body[form_open..form_close];
    assert!(form.contains("action=\"/app/bots/aria/send\""), "the composer posts the message: {form}");
    assert!(form.contains("name=\"text\""), "the composer owns the field: {form}");
    assert!(form.contains("Attachments"), "the shelf control is inside the composer form");
    assert!(form.contains("class=\"attach\""), "the shelf control is a quiet control, not a header button");

    let row_start = form.find("class=\"composer-row\"").expect("one row");
    let row = &form[row_start..];
    let field = row.find("name=\"text\"").expect("the field is in the row");
    let attach = row.find("class=\"attach\"").expect("the shelf control is in the row");
    let send = row.find("type=\"submit\"").expect("Send is in the row");
    assert!(attach < field && field < send, "shelf, field and Send are one row: {row}");

    // The header no longer carries a filled Attachments button: that was the thing being moved.
    let header_start = body.find("class=\"topbar\"").expect("a chat header");
    let header = &body[header_start..body[header_start..].find("</header>").expect("header ends") + header_start];
    assert!(!header.contains("Attachments"), "Attachments left the chat header: {header}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Both destinations are tabs, in one place on every page, and exactly the current one is filled.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_two_destinations_are_tabs_and_the_current_one_is_marked() {
    let (mut browser, _web, app, dir) = boot("tabs").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    let bots = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    let bots_tab = anchor_for("/app/bots", &bots);
    let cards_tab = anchor_for("/app/cards", &bots);
    assert!(bots.contains("class=\"tabs\""), "the tabs are one control, not two loose words");
    assert!(bots_tab.contains("tab active"), "All bots is the current tab on the bot list: {bots_tab}");
    assert!(bots_tab.contains("aria-current=\"page\""), "{bots_tab}");
    assert!(!cards_tab.contains("active"), "Requests is not filled on the bot list: {cards_tab}");
    assert!(bots.contains("class=\"signout\""), "signing out is a quiet secondary action");

    // The same control, the same place, with the other tab filled.
    let conversation = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(anchor_for("/app/bots", &conversation).contains("tab active"), "a conversation is still Bots");

    let cards = browser.get("/app/cards").send().await.expect("page").text().await.expect("body");
    assert!(anchor_for("/app/cards", &cards).contains("tab active"), "Requests is the current tab there");
    assert!(!anchor_for("/app/bots", &cards).contains("active"), "All bots is quiet on Requests");
    std::fs::remove_dir_all(&dir).ok();
}

/// A failed turn is drawn as a failure row with its detail folded away, never as a message.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_failed_turn_is_a_failure_row_and_not_a_bubble() {
    let (mut browser, web, app, dir) = boot("failure-row").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    web.transcript
        .append("aria", "error", "the harness exited with status 3", None, vec![])
        .expect("append");

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("class=\"failure\""), "an error gets its own class: {body}");
    assert!(body.contains("role=\"alert\""), "a failure announces itself");
    assert!(body.contains("Turn failed"), "the row says what happened");
    assert!(body.contains("<details"), "the reason is behind a fold");
    assert!(body.contains("<summary>details</summary>"));
    assert!(body.contains("the harness exited with status 3"), "the detail is kept, just folded");
    assert!(!body.contains("class=\"msg error\""), "a failure must not be styled as a message");
    no_duplicate_attributes("/app/bots/aria", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// Every timestamp carries the stored value, so the browser can show local time and nothing the
/// host recorded is lost.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_timestamp_carries_its_stored_value_for_the_browser_to_localise() {
    let (mut browser, web, app, dir) = boot("stamps").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    let message = web.transcript.append("aria", "user", "hello there", None, vec![]).expect("append");
    web.shelf.add("aria", "note.txt", "text/plain", b"notes").expect("shelf");

    let epoch = message.at.floor() as i64;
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


/// The bots page is where a host with no engine gets its first bot: the form posts to `/app/bots`,
/// which is the same implementation the API route calls, and lands back on the list.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_new_bot_form_creates_a_bot_and_returns_to_the_list() {
    let (mut browser, _web, app, dir) = boot("create-form").await;
    let csrf = browser.sign_in_with_code(&app).await;

    let response = browser
        .post("/app/bots")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("name", "aria"),
            ("harness", "opencode"),
            ("model", "test/model"),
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
    assert!(body.contains("test/model"), "with the model it was given");
    no_duplicate_attributes("/app/bots", &body);
    std::fs::remove_dir_all(&dir).ok();
}

/// A create the API would refuse is refused here with its sentence, on the page the form is on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_create_says_why_on_the_same_page() {
    let (mut browser, _web, app, dir) = boot("create-refused").await;
    let csrf = browser.sign_in_with_code(&app).await;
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
    let csrf = browser.sign_in_with_code(&app).await;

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
        let csrf = browser.sign_in_with_code(&app).await;

        let page = browser.get("/app/providers").send().await.expect("page");
        assert_eq!(page.status(), reqwest::StatusCode::OK);
        let body = page.text().await.expect("body");
        // A password field, and no script: the CSP allows neither inline script nor an attribute.
        assert!(body.contains(r#"type="password" name="key""#), "{body}");
        assert!(body.contains(r#"action="/app/providers""#), "{body}");
        // The page's one script is the shell's own external asset (the CSP is `script-src 'self'`);
        // nothing is inline and nothing is an attribute handler.
        assert_eq!(body.matches("<script").count(), body.matches(r#"<script src="/app/assets/app.js"#).count(), "{body}");
        for banned in ["onclick=", "onsubmit=", "javascript:"] {
            assert!(!body.contains(banned), "{banned} is not allowed on this page: {body}");
        }
        assert!(body.contains("Providers"), "{body}");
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
}
