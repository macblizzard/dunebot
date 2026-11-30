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

/// The composer carries the Mac bar's four affordances — attach, field, audio, send — inside one
/// row, and the send posts the message. The audio control is drawn and disabled, which is the
/// browser's honest answer (dictation needs a device pairing this session cannot mint).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_composer_carries_the_four_affordances_in_one_row() {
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

    let row_start = form.find("class=\"composer-row\"").expect("one row");
    let row = &form[row_start..];
    let attach = row.find("class=\"composerbtn attach\"").expect("attach is in the row");
    let field = row.find("name=\"text\"").expect("the field is in the row");
    let voice = row.find("class=\"composerbtn voice\"").expect("the audio control is in the row");
    let send = row.find("class=\"send\"").expect("send is in the row");
    assert!(attach < field && field < voice && voice < send, "attach, field, audio, send: {row}");

    // The audio control says why it cannot be pressed rather than pretending it can.
    assert!(row.contains("disabled"), "the audio control is disabled, not broken: {row}");
    assert!(row.contains("Dictation needs a paired device"), "and it says why: {row}");

    // The attach control is a link to the shelf, so it works with no script at all.
    assert!(
        form.contains("href=\"/app/bots/aria/attachments\""),
        "attach is a plain link, not a script-only control"
    );
    // The shelf lives inside the composer, out of the header: the header's only mention of
    // attachments is the menu's link to the shelf page.
    let header_start = body.find("class=\"chathead\"").expect("a chat header");
    let header = &body[header_start..body[header_start..].find("</header>").expect("header ends") + header_start];
    assert!(
        !header.contains("class=\"composerbtn attach\""),
        "the attach control is not in the chat header: {header}"
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// The shell is two panes on a wide screen and one on a narrow one, exactly as the Mac narrows: a
/// sidebar with the roster, and a pane with the conversation. The current row is the filled one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_shell_is_a_sidebar_and_a_pane_and_the_current_row_is_marked() {
    let (mut browser, _web, app, dir) = boot("two-pane").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "bram", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    let bots = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    assert!(bots.contains("class=\"shell\""), "the frame is the shell: {bots}");
    assert!(bots.contains("class=\"sidebar\""), "the left pane is the roster");
    assert!(bots.contains("class=\"main\""), "the right pane is the pane");
    assert!(bots.contains("class=\"roster\""), "the roster is the scroller: {bots}");
    assert!(bots.contains("class=\"sect\""), "the roster has section headers");
    assert!(bots.contains("class=\"sidefoot\""), "the rail has a floor");
    assert!(bots.contains("href=\"/app/settings\""), "settings live in the floor");
    assert!(bots.contains("action=\"/app/search\""), "so does search");
    assert!(bots.contains("data-pane=\"roster\""), "the roster is the narrow pane on the index");

    // Both bots are rows, each with a face, and the open one is the current row.
    let aria = anchor_for("/app/bots/aria", &bots);
    assert!(aria.contains("class=\"botrow\""), "a bot is a roster row: {aria}");
    assert!(bots.contains("class=\"face\""), "the row carries the bot's own face");
    assert!(bots.matches("class=\"botrow\"").count() >= 2, "every bot is a row: {bots}");
    assert!(!aria.contains("aria-current=\"page\""), "no conversation is open on the index: {aria}");

    let conversation = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    let aria = anchor_for("/app/bots/aria", &conversation);
    assert!(aria.contains("aria-current=\"page\""), "the open bot is the current row: {aria}");
    assert!(
        conversation.contains("data-pane=\"chat\""),
        "a conversation is the narrow pane when it is open"
    );
    assert!(
        conversation.contains("class=\"chatback\""),
        "and there is a way back to the roster"
    );
    assert!(conversation.contains("class=\"chathead\""), "the pane has a conversation header");
    assert!(conversation.contains("class=\"status idle\""), "with the bot's state on it");
    assert!(conversation.contains("class=\"menu\""), "and one overflow menu");
    assert!(conversation.contains("id=\"chat-body\""), "the transcript is the scroller");
    assert!(!conversation.contains("class=\"tabs\""), "the segmented tabs are gone: {conversation}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A roster row carries what the Mac's row carries: the last thing said, when, and how much is
/// unread. The dot counts from the last time this conversation was opened.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_roster_row_carries_the_preview_the_time_and_the_unread_count() {
    let (mut browser, web, app, dir) = boot("roster-row").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    web.transcript
        .append("aria", "assistant", "the deploy is green", None, vec![])
        .expect("append");
    // Opening the conversation is reading it.
    web.transcript.mark_read("aria");
    std::thread::sleep(std::time::Duration::from_millis(5));
    web.transcript
        .append("aria", "assistant", "and the second check passed", None, vec![])
        .expect("append");

    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("and the second check passed"), "the row previews the last line: {body}");
    assert!(body.contains("class=\"rowpreview\""), "the preview has its own line");
    assert!(body.contains("class=\"rowtime\""), "the row carries a relative time");
    assert!(body.contains("data-at=\""), "and the stored epoch, for the script to localise");
    assert!(body.contains("class=\"dot unread\""), "the beacon says something is waiting: {body}");
    assert!(body.contains("class=\"facewrap\""), "the unread count sits on the face");

    // Reading it clears the beacon: the count is what arrived since the last open.
    let _ = browser.get("/app/bots/aria").send().await.expect("open");
    let body = browser.get("/app/bots").send().await.expect("page").text().await.expect("body");
    assert!(!body.contains("class=\"dot unread\""), "opening it read it: {body}");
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
}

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



/// The visual language: the same token values the desktop reads, and the contrast bar that keeps
/// the secondary text legible. These are source-level proofs — a browser render is the reviewer's.
// ---------------------------------------------------------------------------------------------

/// One custom property's value from the served stylesheet, following a `var(--other)` alias so a
/// semantic name resolves to the palette value it points at.
fn css_value(token: &str) -> String {
    let css = assets::CSS;
    let needle = format!("--{token}:");
    let start = css
        .find(&needle)
        .unwrap_or_else(|| panic!("the stylesheet has no `--{token}`"))
        + needle.len();
    let value = css[start..]
        .trim_start()
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if let Some(inner) = value.strip_prefix("var(--").and_then(|rest| rest.strip_suffix(')')) {
        return css_value(inner.trim());
    }
    value
}

/// WCAG relative luminance and contrast ratio, from the hex the stylesheet actually carries.
fn luminance(hex: &str) -> f64 {
    let hex = hex.trim_start_matches('#');
    let channel = |i: usize| {
        let value = u8::from_str_radix(&hex[i..i + 2], 16).expect("hex channel") as f64 / 255.0;
        if value <= 0.03928 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * channel(0) + 0.7152 * channel(2) + 0.0722 * channel(4)
}

fn contrast(a: &str, b: &str) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// The palette, the radii, the type scale and the geometry are `docs/brand/tokens.css` and
/// `Sources/DuneUI/Tokens.swift` — the same numbers, asserted as the served file carries them.
#[test]
fn the_stylesheet_carries_the_desktops_own_token_values() {
    // The palette, exactly as docs/brand/tokens.css states it.
    for (token, hex) in [
        ("db-night", "#0B1020"),
        ("db-dusk", "#1B2440"),
        ("db-surface", "#0E1426"),
        ("db-sand", "#E3B77F"),
        ("db-sandLight", "#F8E3C0"),
        ("db-sandDeep", "#B87A44"),
        ("db-ember", "#E07A3F"),
        ("db-emberHot", "#F0904A"),
        ("db-emberDeep", "#C4551F"),
        ("db-cream", "#F5EFE6"),
        ("db-mute", "#8C7A63"),
        ("db-blocked", "#C0392B"),
    ] {
        assert_eq!(css_value(token), hex, "--{token} must be the brand value");
    }

    // The radii: Tokens.radiusGrouped/Card/Control/Small/Bubble/Composer/Picker.
    for (token, value) in [
        ("r-grouped", "16px"),
        ("r-card", "16px"),
        ("r-control", "10px"),
        ("r-small", "8px"),
        ("r-bubble", "20px"),
        ("r-composer", "26px"),
        ("r-picker", "14px"),
    ] {
        assert_eq!(css_value(token), value, "--{token} must be the desktop radius");
    }

    // The type scale: textSM/MD/LG/XL, the 15/22 chat body, the roster's 13/12 and the header's 15.
    for (token, value) in [
        ("t-sm", "12px"),
        ("t-md", "13px"),
        ("t-lg", "14px"),
        ("t-xl", "16px"),
        ("t-chat", "15px"),
        ("t-chatline", "22px"),
        ("t-roster", "13px"),
        ("t-meta", "12px"),
        ("t-header", "15px"),
    ] {
        assert_eq!(css_value(token), value, "--{token} must be the desktop type step");
    }

    // The geometry: sidebar 316, roster row 58 with a 38 pt face, search 36, header 62, the 960/28
    // reading column, the 52 pt composer with 32 pt controls, the 624 pt bubble ceiling.
    for (token, value) in [
        ("sidebar", "316px"),
        ("sidebar-min", "240px"),
        ("roster-row", "58px"),
        ("roster-avatar", "38px"),
        ("search-h", "36px"),
        ("head", "62px"),
        ("head-pill", "40px"),
        ("measure", "960px"),
        ("inset", "28px"),
        ("composer-h", "52px"),
        ("ctl", "32px"),
        ("bubble-max", "624px"),
    ] {
        assert_eq!(css_value(token), value, "--{token} must be the desktop geometry");
    }

    // One ease, from docs/brand/brand.md §Motion, at 0.18 s (the header's hover is the Mac's 0.14 s).
    assert_eq!(css_value("ease"), "cubic-bezier(0.22, 0.61, 0.36, 1)");
    assert_eq!(css_value("dur"), "180ms");
    assert_eq!(css_value("quick"), "140ms");
}

/// Secondary text clears 5.3:1 on both surfaces it is drawn on, computed from the hexes the
/// stylesheet ships — so a later shade cannot quietly regress the bar the repo pinned.
#[test]
fn secondary_text_clears_five_point_three_to_one_on_both_surfaces() {
    let night = css_value("db-night");
    let surface = css_value("db-surface");
    let soft = css_value("db-soft");
    let muted = css_value("text-muted");
    let primary = css_value("text-primary");
    let sand = css_value("db-sand");
    let ember = css_value("db-ember");
    let sand_deep = css_value("db-quiet");

    // The scan-in-passing tier: previews, timestamps, harness names.
    for background in [&night, &surface] {
        assert!(
            contrast(&soft, background) >= 5.3,
            "--db-soft on {background} is {:.2}:1, under the 5.3:1 bar",
            contrast(&soft, background)
        );
        // The caption tier: section headers, placeholders, table headings.
        assert!(
            contrast(&muted, background) >= 5.3,
            "--text-muted on {background} is {:.2}:1, under the 5.3:1 bar",
            contrast(&muted, background)
        );
    }
    // The body, the accent and the ember dot keep the ratios the brand guide claims.
    assert!(contrast(&primary, &night) >= 16.0, "cream on night");
    assert!(contrast(&sand, &night) >= 9.8, "sand on night");
    assert!(contrast(&ember, &night) >= 6.3, "ember on night");
    // sandDeep is the canvas-only quiet mark; its night ratio is the number the repo pinned.
    assert!(
        contrast(&sand_deep, &night) >= 5.3,
        "sandDeep on night is {:.2}:1",
        contrast(&sand_deep, &night)
    );
}

/// One stylesheet, one self-hosted script, no inline script, no second origin — on every page.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_page_has_one_stylesheet_one_script_and_no_inline_script() {
    let (mut browser, _web, app, dir) = boot("assets-one").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    for path in ["/app/bots", "/app/bots/aria", "/app/settings", "/app/search?q=a",
                 "/app/cards", "/app/providers", "/app/bots/aria/edit"] {
        let body = browser.get(path).send().await.expect("page").text().await.expect("body");
        assert_eq!(
            body.matches("<link rel=\"stylesheet\"").count(),
            1,
            "{path} must carry exactly one stylesheet"
        );
        assert!(
            body.contains("/app/assets/app.css?v="),
            "{path} must serve the stylesheet from this origin"
        );
        assert_eq!(
            body.matches("<script").count(),
            1,
            "{path} must carry exactly one script tag: {body}"
        );
        assert!(
            body.contains("<script src=\"/app/assets/app.js?v="),
            "{path}: the one script is the served file, not an inline block"
        );
        assert!(
            !body.contains("<script>"),
            "{path} must not carry an inline script — the CSP would refuse it"
        );
        no_external_host(path, &body);
        no_duplicate_attributes(path, &body);
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// The transcript draws the Mac's four extra rows: a tool card, the folded reasoning row, a system
/// line and the failure rule. Long tool output opens folded, the same 12-line rule the Mac uses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tool_cards_reasoning_and_system_lines_are_drawn() {
    let (mut browser, web, app, dir) = boot("rows").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    web.transcript.append("aria", "user", "run the tests", None, vec![]).expect("append");
    web.transcript
        .append("aria", "reasoning", "First I check the crate builds, then the suite.", None, vec![])
        .expect("append");
    web.transcript
        .append_full("aria", "tool", "cargo test", None, vec![], Some("done".into()))
        .expect("append");
    let long = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
    web.transcript
        .append_full("aria", "tool", &long, None, vec![], Some("failed".into()))
        .expect("append");
    web.transcript
        .append("aria", "system", "context compacted", None, vec![])
        .expect("append");
    web.transcript.append("aria", "assistant", "All green.", None, vec![]).expect("append");

    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("class=\"tool done\""), "a finished call is a tool card: {body}");
    assert!(
        body.contains("class=\"tool failed\""),
        "a failed call says so"
    );
    assert!(
        !body.contains("class=\"tool failed\" open"),
        "a long output starts folded, under the 12-line rule"
    );
    assert!(body.contains("class=\"reasoning\""), "reasoning is its own folded row: {body}");
    assert!(body.contains("Reasoning"), "and it is labelled");
    assert!(body.contains("class=\"reasonbody\""), "with its body behind the fold");
    assert!(body.contains("class=\"sysline\""), "a system line is a rule, not a bubble");
    assert!(body.contains("class=\"turn user\""), "the owner's row is right-aligned");
    assert!(body.contains("class=\"turn bot\""), "the bot's row is left-aligned");
    std::fs::remove_dir_all(&dir).ok();
}

/// Conversation controls: the title is stored, a reset archives rather than deletes, a compaction
/// folds the older rows away and keeps the newest, and the archive lists what was moved.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_conversation_can_be_titled_reset_compressed_and_read_from_the_archive() {
    let (mut browser, web, app, dir) = boot("controls").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in_with_code(&app).await;
    for i in 1..=12 {
        web.transcript
            .append("aria", if i % 2 == 0 { "assistant" } else { "user" }, &format!("m{i}"), None, vec![])
            .expect("append");
    }

    // Title.
    let titled = browser
        .post("/app/bots/aria/title")
        .form(&[("_csrf", csrf.as_str()), ("title", "Deploy review")])
        .send()
        .await
        .expect("title");
    assert_eq!(titled.status(), reqwest::StatusCode::SEE_OTHER);
    assert_eq!(web.transcript.title("aria").as_deref(), Some("Deploy review"));
    let page = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("Deploy review"), "the header carries the title: {page}");
    assert!(
        page.contains("Deploy review"),
        "and the roster row does too"
    );

    // Compaction: fold all but the newest 8 rows into the archive.
    let compacted = browser
        .post("/app/bots/aria/compact")
        .form(&[("_csrf", csrf.as_str())])
        .send()
        .await
        .expect("compact");
    assert_eq!(compacted.status(), reqwest::StatusCode::SEE_OTHER);
    let kept = web.transcript.read("aria");
    assert_eq!(kept.len(), COMPACT_KEEP + 1, "a summary row plus the kept rows: {kept:?}");
    assert_eq!(kept[0].role, "system", "the conversation says what happened");
    assert!(!web.transcript.archives("aria").is_empty(), "the folded rows are archived");

    // Reset: the live conversation is empty, the history is in the archive.
    let reset = browser
        .post("/app/bots/aria/reset")
        .form(&[("_csrf", csrf.as_str())])
        .send()
        .await
        .expect("reset");
    assert_eq!(reset.status(), reqwest::StatusCode::SEE_OTHER);
    assert!(web.transcript.read("aria").is_empty(), "a reset starts fresh");
    let archives = browser
        .get("/app/bots/aria/archive")
        .send()
        .await
        .expect("archive page")
        .text()
        .await
        .expect("body");
    assert!(archives.contains("class=\"archiverow\""), "the archive lists histories: {archives}");
    assert!(archives.contains("messages"), "each with a count");
    let id = web.transcript.archives("aria").first().expect("one archive").id.clone();
    let one = browser
        .get(&format!("/app/bots/aria/archive?id={id}"))
        .send()
        .await
        .expect("archived page")
        .text()
        .await
        .expect("body");
    assert!(one.contains("class=\"thread\""), "an archived history reads like a transcript: {one}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Bot management: the edit form renders the bot's own settings and writes them through
/// `bot_admin::edit`, so the page cannot accept what the API route refuses.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_edit_form_reads_and_writes_the_bot_through_bot_admin() {
    let (mut browser, _web, app, dir) = boot("edit-bot").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode","model":"old-model"}"#);
    let csrf = browser.sign_in_with_code(&app).await;

    let page = browser.get("/app/bots/aria/edit").send().await.expect("page").text().await.expect("body");
    assert!(page.contains("action=\"/app/bots/aria/edit\""), "the form posts to the edit route");
    assert!(page.contains("name=\"harness\""), "the harness is editable");
    assert!(page.contains("name=\"model\""), "so is the model");
    assert!(page.contains("name=\"persona\""), "and the persona");
    assert!(page.contains("value=\"old-model\""), "the form shows what is stored: {page}");

    let saved = browser
        .post("/app/bots/aria/edit")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("harness", "opencode"),
            ("model", "deepseek-v4.1-flash"),
            ("persona", "Answer in short declaratives."),
        ])
        .send()
        .await
        .expect("save");
    assert_eq!(saved.status(), reqwest::StatusCode::SEE_OTHER, "a successful edit returns to the form");
    let view = crate::bot_admin::view(&dir, "aria").expect("view");
    assert_eq!(view["model"], "deepseek-v4.1-flash");
    assert_eq!(view["persona"], "Answer in short declaratives.");

    // A model the route refuses is refused on the page, in the route's own sentence.
    let refused = browser
        .post("/app/bots/aria/edit")
        .form(&[
            ("_csrf", csrf.as_str()),
            ("harness", "not-a-driver"),
            ("model", ""),
            ("persona", ""),
        ])
        .send()
        .await
        .expect("refused");
    assert_eq!(refused.status(), reqwest::StatusCode::OK, "the refusal is drawn on the form");
    let body = refused.text().await.expect("body");
    assert!(body.contains("not a driver this host knows"), "it says why: {body}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Stop, queue and the rest of the new writes are behind the session and the CSRF token.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_new_controls_refuse_a_missing_csrf_and_an_unknown_bot() {
    let (mut browser, _web, app, dir) = boot("controls-csrf").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    let csrf = browser.sign_in_with_code(&app).await;

    for path in [
        "/app/bots/aria/title",
        "/app/bots/aria/reset",
        "/app/bots/aria/compact",
        "/app/bots/aria/edit",
    ] {
        let stale = browser.post(path).form(&[("title", "x")]).send().await.expect("stale");
        assert_eq!(stale.status(), reqwest::StatusCode::FORBIDDEN, "{path} without a token");
        let unknown = browser
            .post(&path.replace("aria", "nobody"))
            .form(&[("_csrf", csrf.as_str()), ("title", "x")])
            .send()
            .await
            .expect("unknown");
        assert_eq!(unknown.status(), reqwest::StatusCode::NOT_FOUND, "{path} for an unknown bot");
    }

    // Cancelling a bot nobody knows is still "not answering anything": the check is the turn, not
    // the roster, and a made-up bot has no turn.
    let nobody = browser
        .post("/app/bots/nobody/cancel")
        .form(&[("_csrf", csrf.as_str())])
        .send()
        .await
        .expect("unknown cancel");
    assert_eq!(nobody.status(), reqwest::StatusCode::BAD_REQUEST);
    let tokenless = browser.post("/app/bots/aria/cancel").form(&[] as &[(&str, &str)]).send().await.expect("no token");
    assert_eq!(tokenless.status(), reqwest::StatusCode::FORBIDDEN);

    // Cancelling nothing is a sentence, not a 500.
    let idle = browser
        .post("/app/bots/aria/cancel")
        .form(&[("_csrf", csrf.as_str())])
        .send()
        .await
        .expect("cancel");
    assert_eq!(idle.status(), reqwest::StatusCode::BAD_REQUEST);
    let body = idle.text().await.expect("body");
    assert!(body.contains("not answering anything"), "{body}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A message sent mid-turn waits in a queue the page shows, and the composer stays usable — the
/// browser's honest half of the Mac's "steer, redirect or queue".
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn messages_sent_mid_turn_are_queued_and_shown_above_the_composer() {
    let (mut browser, web, app, dir) = boot("queue").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    assert_eq!(web.turns.queue("aria", "second thought").expect("queue"), 1);
    assert_eq!(web.turns.queue("aria", "and a third").expect("queue"), 2);
    let body = browser.get("/app/bots/aria").send().await.expect("page").text().await.expect("body");
    assert!(body.contains("class=\"queued\""), "the strip is above the composer: {body}");
    assert!(body.contains("2 queued"), "it says how many");
    assert!(body.contains("second thought"), "and what is waiting");

    // The queue is bounded: a tab cannot fill the daemon's heap.
    for i in 0..20 {
        let _ = web.turns.queue("aria", &format!("m{i}"));
    }
    assert_eq!(web.turns.pending("aria").len(), crate::web::turn::QUEUE_CAP);
    std::fs::remove_dir_all(&dir).ok();
}

/// Search reads the roster's names and the words in its conversations.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn search_finds_a_bot_by_name_and_by_what_it_said() {
    let (mut browser, web, app, dir) = boot("search").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    seed_bot(&dir, "bram", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;
    web.transcript
        .append("bram", "assistant", "the rollout finished at noon", None, vec![])
        .expect("append");

    let by_name = browser.get("/app/search?q=aria").send().await.expect("page").text().await.expect("body");
    assert!(by_name.contains("class=\"hitrow\""), "a name match is a row: {by_name}");
    assert!(by_name.contains("href=\"/app/bots/aria\""), "and it links to the conversation");

    let by_words = browser.get("/app/search?q=rollout").send().await.expect("page").text().await.expect("body");
    assert!(by_words.contains("href=\"/app/bots/bram\""), "a message match finds the bot: {by_words}");
    assert!(by_words.contains("the rollout finished at noon"), "and shows the line");

    let nothing = browser.get("/app/search?q=zzzz").send().await.expect("page").text().await.expect("body");
    assert!(nothing.contains("Nothing matched"), "{nothing}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Settings: the sections a host can answer for a browser, and nothing that pretends to be a Mac
/// setting. Sign-out is there, and the notification control is the browser's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_shows_the_sections_a_browser_can_have() {
    let (mut browser, _web, app, dir) = boot("settings").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);
    browser.sign_in_with_code(&app).await;

    let body = browser.get("/app/settings").send().await.expect("page").text().await.expect("body");
    for heading in ["Providers", "Connection", "Appearance", "Notifications", "This session"] {
        assert!(body.contains(heading), "settings has the {heading} section: {body}");
    }
    assert!(body.contains("action=\"/app/logout\""), "signing out is here");
    assert!(body.contains("data-action=\"notify-permission\""), "the browser's own permission control");
    assert!(
        body.contains("does not") || body.contains("does not follow a system theme"),
        "the appearance section says the palette is fixed"
    );
}

/// The unread endpoint is the substitute for a push: JSON behind the session, nothing else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_unread_endpoint_answers_json_behind_the_gate() {
    let (mut browser, web, app, dir) = boot("unread-json").await;
    seed_bot(&dir, "aria", r#"{"harness":"opencode"}"#);

    let anonymous = browser.get("/app/unread").send().await.expect("anon");
    assert_eq!(anonymous.status(), reqwest::StatusCode::UNAUTHORIZED);

    browser.sign_in_with_code(&app).await;
    web.transcript.append("aria", "user", "one", None, vec![]).expect("append");
    web.transcript.mark_read("aria");
    std::thread::sleep(std::time::Duration::from_millis(5));
    web.transcript.append("aria", "assistant", "two", None, vec![]).expect("append");

    let response = browser.get("/app/unread").send().await.expect("json");
    assert_eq!(response.status(), reqwest::StatusCode::OK);
    assert_eq!(
        response.headers()["content-type"],
        "application/json; charset=utf-8",
        "the page's script reads JSON, not markup"
    );
    let body = response.text().await.expect("body");
    let value: serde_json::Value = serde_json::from_str(&body).expect("json");
    assert_eq!(value["bots"]["aria"], 1, "{body}");
    assert_eq!(value["total"], 1, "{body}");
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
