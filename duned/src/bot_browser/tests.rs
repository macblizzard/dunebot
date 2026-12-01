//! The browser route tests, against a **fake CDP server**.
//!
//! There is no Chromium in the unit suite and there should not be one: a test that needs a browser
//! binary can only run on a machine that has it, and this is the suite every commit runs. So the
//! protocol is what is faked — a `TcpListener` that answers `/json/list`, upgrades a WebSocket and
//! replies to the handful of DevTools methods this module calls — and the tests drive the real route
//! handlers, the real `cdp` client and the real handshake. What that proves is exactly the part that
//! tends to rot: the method names, the parameters, the shapes the handlers return, and the refusals.
//!
//! What it cannot prove is that Chromium *accepts* those calls; that is `docs/BOT-COMPUTER.md`'s
//! recorded run against the real image (the four measured proofs).

use super::*;
use axum::http::{HeaderValue, HeaderMap};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

// ---- the fake browser ---------------------------------------------------------------------------

/// What the fake server saw: one `method name + params` string per DevTools call, in order.
type Calls = Arc<Mutex<Vec<Value>>>;

struct Fake {
    port: u16,
    calls: Calls,
}

/// A PNG of `width × height` that is a real PNG (signature, IHDR, one compressed IDAT) — the size is
/// the point: the screenshot route reads it out of the image, not out of a second answer.
fn png(width: u16, height: u16) -> Vec<u8> {
    use std::io::Write as _;
    let mut raw = Vec::with_capacity((width as usize * 3 + 1) * height as usize);
    for _ in 0..height {
        raw.push(0);
        raw.extend(std::iter::repeat(0x2bu8).take(width as usize * 3));
    }
    let mut compressed = Vec::new();
    {
        let mut encoder = flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::fast());
        encoder.write_all(&raw).unwrap();
        encoder.finish().unwrap();
    }
    fn chunk(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) {
        out.extend_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend_from_slice(tag);
        out.extend_from_slice(data);
        let mut crc = 0xffff_ffffu32;
        for byte in tag.iter().chain(data.iter()) {
            crc ^= *byte as u32;
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        out.extend_from_slice(&(crc ^ 0xffff_ffff).to_be_bytes());
    }
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(width as u32).to_be_bytes());
    ihdr.extend_from_slice(&(height as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &compressed);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn spawn_fake() -> Fake {
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("a loopback port");
    let port = listener.local_addr().unwrap().port();
    let calls: Calls = Arc::new(Mutex::new(Vec::new()));
    let seen = calls.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { break };
            let seen = seen.clone();
            std::thread::spawn(move || {
                let _ = serve(stream, port, &seen);
            });
        }
    });
    Fake { port, calls }
}

fn serve(mut stream: TcpStream, port: u16, calls: &Calls) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if stream.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let text = String::from_utf8_lossy(&head).to_string();
    let path = text.lines().next().unwrap_or_default().split(' ').nth(1).unwrap_or("/").to_string();
    let upgrade = text.to_ascii_lowercase().contains("upgrade: websocket");

    if !upgrade {
        let body = match path.as_str() {
            "/json/version" => serde_json::json!({
                "Browser": "Chromium/142.0.7444.59",
                "Protocol-Version": "1.3",
                "User-Agent": "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.7444.59 Safari/537.36",
                "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/browser/FAKE"),
            })
            .to_string(),
            "/json/list" => serde_json::json!([{
                "id": "PAGE1",
                "type": "page",
                "title": "Start",
                "url": "file:///start.html",
                "webSocketDebuggerUrl": format!("ws://127.0.0.1:{port}/devtools/page/PAGE1"),
            }])
            .to_string(),
            _ => "{}".to_string(),
        };
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes())?;
        return Ok(());
    }

    // The WebSocket handshake: an `accept` this server does not verify is enough for a client that
    // only checks the 101.
    stream.write_all(
        b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
          Sec-WebSocket-Accept: ZHVuZWJvdC1mYWtlLWNkcC1zZXJ2ZXI=\r\n\r\n",
    )?;
    loop {
        let Some((opcode, payload)) = read_frame(&mut stream) else { return Ok(()) };
        match opcode {
            0x8 => return Ok(()),
            0x9 => {
                write_frame(&mut stream, 0xA, &payload)?;
                continue;
            }
            0x1 => {}
            _ => continue,
        }
        let Ok(request) = serde_json::from_slice::<Value>(&payload) else { continue };
        let method = request.get("method").and_then(Value::as_str).unwrap_or_default();
        let params = request.get("params").cloned().unwrap_or(Value::Null);
        calls.lock().unwrap().push(serde_json::json!({ "method": method, "params": params }));
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let result = match method {
            "Runtime.evaluate" => {
                let expression = params.get("expression").and_then(Value::as_str).unwrap_or_default();
                if expression.contains("readyState") {
                    serde_json::json!({ "result": { "type": "string", "value": "complete" } })
                } else if expression.contains("document.title") {
                    serde_json::json!({ "result": { "type": "string", "value": "Example Domain" } })
                } else if expression.contains("location.href") {
                    serde_json::json!({ "result": { "type": "string", "value": "https://example.com/" } })
                } else if expression.contains("activeElement") {
                    serde_json::json!({ "result": { "type": "object", "value": { "tag": "INPUT", "name": "q" } } })
                } else if expression.contains("querySelector") {
                    // The focus expression: the page has the field the test names.
                    serde_json::json!({
                        "result": {
                            "type": "object",
                            "value": { "tag": "INPUT", "name": "password", "type": "password", "id": "pw" }
                        }
                    })
                } else {
                    serde_json::json!({ "result": { "type": "number", "value": 42 } })
                }
            }
            "Page.getLayoutMetrics" => serde_json::json!({
                "cssLayoutViewport": { "clientWidth": 1160, "clientHeight": 693, "pageX": 0, "pageY": 0 }
            }),
            "Page.captureScreenshot" => {
                let png = png(1160, 693);
                serde_json::json!({
                    "data": base64::Engine::encode(&base64::engine::general_purpose::STANDARD, png)
                })
            }
            "Page.navigate" => serde_json::json!({ "frameId": "PAGE1", "loaderId": "L1" }),
            "Page.enable" => serde_json::json!({}),
            "Page.addScriptToEvaluateOnNewDocument" => serde_json::json!({ "identifier": "1" }),
            "Emulation.setTimezoneOverride" | "Emulation.setLocaleOverride"
            | "Emulation.setUserAgentOverride" => serde_json::json!({}),
            "Input.dispatchMouseEvent" | "Input.insertText" | "Input.dispatchKeyEvent" => {
                serde_json::json!({})
            }
            other => {
                let answer = serde_json::json!({
                    "id": id,
                    "error": { "code": -32601, "message": format!("no such method: {other}") }
                });
                write_frame(&mut stream, 0x1, answer.to_string().as_bytes())?;
                continue;
            }
        };
        let answer = serde_json::json!({ "id": id, "result": result });
        write_frame(&mut stream, 0x1, answer.to_string().as_bytes())?;
    }
}

fn read_frame(stream: &mut TcpStream) -> Option<(u8, Vec<u8>)> {
    let mut head = [0u8; 2];
    stream.read_exact(&mut head).ok()?;
    let opcode = head[0] & 0x0F;
    let masked = head[1] & 0x80 != 0;
    let mut length = (head[1] & 0x7F) as usize;
    if length == 126 {
        let mut two = [0u8; 2];
        stream.read_exact(&mut two).ok()?;
        length = u16::from_be_bytes(two) as usize;
    } else if length == 127 {
        let mut eight = [0u8; 8];
        stream.read_exact(&mut eight).ok()?;
        length = u64::from_be_bytes(eight) as usize;
    }
    let mask = if masked {
        let mut four = [0u8; 4];
        stream.read_exact(&mut four).ok()?;
        Some(four)
    } else {
        None
    };
    let mut payload = vec![0u8; length];
    stream.read_exact(&mut payload).ok()?;
    if let Some(mask) = mask {
        for (i, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[i % 4];
        }
    }
    Some((opcode, payload))
}

fn write_frame(stream: &mut TcpStream, opcode: u8, payload: &[u8]) -> std::io::Result<()> {
    let mut frame = vec![0x80 | opcode];
    if payload.len() < 126 {
        frame.push(payload.len() as u8);
    } else if payload.len() <= u16::MAX as usize {
        frame.push(126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    } else {
        frame.push(127);
        frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
    }
    frame.extend_from_slice(payload);
    stream.write_all(&frame)
}

/// Register a fake browser for one profile, so `current()` finds it and every route's `page_for`
/// dials the fake server. `std::process::id()` is the "pid": it is alive, which is what `current`
/// checks, and no test ever signals it.
fn served(profile: &str) -> (PathBuf, Calls) {
    let fake = spawn_fake();
    let home = crate::test_support::scratch("bot-browser");
    browsers().lock().unwrap().insert(
        profile.to_string(),
        Running {
            pid: std::process::id(),
            cdp_port: fake.port,
            profile: profile.to_string(),
            profile_dir: home.join("profile"),
            display: 90,
            window: (1160, 693),
            started: 0,
            prepared: true,
        },
    );
    (home, fake.calls)
}

fn device_headers() -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert("authorization", HeaderValue::from_static("Bearer test-local-token"));
    headers
}

fn state(home: &std::path::Path) -> Arc<AppState> {
    Arc::new(crate::test_support::state(home))
}

fn body(response: Result<Json<Value>, (StatusCode, Json<Value>)>) -> Value {
    match response {
        Ok(Json(value)) => value,
        Err((status, Json(value))) => panic!("refused with {status}: {value}"),
    }
}

fn refusal(response: Result<Json<Value>, (StatusCode, Json<Value>)>) -> (StatusCode, String) {
    match response {
        Ok(Json(value)) => panic!("expected a refusal, got {value}"),
        Err((status, Json(value))) => {
            (status, value.get("detail").and_then(Value::as_str).unwrap_or_default().to_string())
        }
    }
}

fn called(calls: &Calls, method: &str) -> Vec<Value> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|call| call.get("method").and_then(Value::as_str) == Some(method))
        .map(|call| call.get("params").cloned().unwrap_or(Value::Null))
        .collect()
}

// ---- status -------------------------------------------------------------------------------------

#[tokio::test]
async fn status_reports_the_running_browser_its_targets_and_its_window() {
    let (home, _) = served("status-bot");
    let st = state(&home);
    let answer = body(
        super::status(State(st), device_headers(), Path("status-bot".to_string())).await,
    );
    assert_eq!(answer["running"], json!(true));
    assert_eq!(answer["installed"], json!(true));
    assert_eq!(answer["blocker"], Value::Null);
    assert_eq!(answer["window"]["width"], json!(1160));
    assert_eq!(answer["display"], json!(":90"));
    assert_eq!(answer["targets"][0]["title"], json!("Start"));
    assert_eq!(answer["targets"][0]["type"], json!("page"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn status_with_no_browser_and_no_binary_names_the_install() {
    // The override is the only way to say "this image has no chromium" without touching the image;
    // it is process-wide, so this test owns the environment while it runs.
    let _guard = crate::display_host::tests::env_guard();
    let home = crate::test_support::scratch("bot-browser-absent");
    std::env::set_var("DUNE_CHROMIUM_BIN", "/nonexistent/chromium");
    let answer = body(
        super::status(State(state(&home)), device_headers(), Path("absent-bot".to_string())).await,
    );
    std::env::remove_var("DUNE_CHROMIUM_BIN");
    assert_eq!(answer["running"], json!(false));
    assert_eq!(answer["installed"], json!(false));
    let blocker = answer["blocker"].as_str().expect("a sentence, not null");
    assert!(blocker.contains("chromium"), "{blocker}");
    assert!(blocker.contains("apk add chromium"), "it must say how to install it: {blocker}");
    assert_eq!(blocker.matches(". ").count(), 0, "one sentence: {blocker}");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_browser_route_without_a_device_credential_is_refused() {
    let (home, _) = served("noauth-bot");
    let st = state(&home);
    let (status, detail) = refusal(super::status(State(st), HeaderMap::new(), Path("noauth-bot".into())).await);
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(detail, "missing bearer token");
    let _ = std::fs::remove_dir_all(&home);
}

// ---- tabs, navigate, screenshot -----------------------------------------------------------------

#[tokio::test]
async fn tabs_lists_the_page_targets() {
    let (home, _) = served("tabs-bot");
    let answer = body(super::tab_list(State(state(&home)), device_headers(), Path("tabs-bot".into())).await);
    assert_eq!(answer["tabs"][0]["id"], json!("PAGE1"));
    assert_eq!(answer["tabs"][0]["type"], json!("page"));
    assert_eq!(answer["bot"], json!("tabs-bot"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn navigate_returns_the_new_title_and_state() {
    let (home, _) = served("nav-bot");
    let answer = body(
        super::navigate_route(
            State(state(&home)),
            device_headers(),
            Path("nav-bot".into()),
            Json(NavigateBody { url: "https://example.com/".to_string(), start: true }),
        )
        .await,
    );
    assert_eq!(answer["url"], json!("https://example.com/"));
    assert_eq!(answer["title"], json!("Example Domain"));
    assert_eq!(answer["readyState"], json!("complete"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn navigate_refuses_a_javascript_url() {
    let (home, _) = served("nav-js");
    let (status, detail) = refusal(
        super::navigate_route(
            State(state(&home)),
            device_headers(),
            Path("nav-js".into()),
            Json(NavigateBody { url: "javascript:alert(1)".to_string(), start: true }),
        )
        .await,
    );
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(detail.contains("not a page address"), "{detail}");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn screenshot_is_a_png_data_url_at_the_pages_own_size() {
    let (home, _) = served("shot-bot");
    let answer = body(
        super::screenshot_route(State(state(&home)), device_headers(), Path("shot-bot".into())).await,
    );
    let url = answer["dataUrl"].as_str().expect("a data URL");
    assert!(url.starts_with("data:image/png;base64,"), "{url}");
    let bytes = base64::Engine::decode(
        &base64::engine::general_purpose::STANDARD,
        url.trim_start_matches("data:image/png;base64,"),
    )
    .expect("valid base64");
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    assert_eq!(answer["width"], json!(1160));
    assert_eq!(answer["height"], json!(693));
    assert_eq!(answer["bytes"], json!(bytes.len()));
    assert_eq!(crate::cdp::png_size(&bytes), Some((1160, 693)), "the size is the image's own");
    let _ = std::fs::remove_dir_all(&home);
}

// ---- click, type, keys, eval --------------------------------------------------------------------

#[tokio::test]
async fn click_sends_a_press_and_a_release_at_the_point() {
    let (home, calls) = served("click-bot");
    let answer = body(
        super::click_route(
            State(state(&home)),
            device_headers(),
            Path("click-bot".into()),
            Json(ClickBody { x: 120, y: 240, button: "left".into() }),
        )
        .await,
    );
    assert_eq!(answer["clicked"]["x"], json!(120));
    assert_eq!(answer["clicked"]["button"], json!("left"));
    assert_eq!(answer["viewport"]["width"], json!(1160));
    let events = called(&calls, "Input.dispatchMouseEvent");
    assert_eq!(events.len(), 3, "move, press, release");
    assert_eq!(events[1]["type"], json!("mousePressed"));
    assert_eq!(events[1]["buttons"], json!(1));
    assert_eq!(events[2]["type"], json!("mouseReleased"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_click_outside_the_page_is_refused_before_anything_is_sent() {
    let (home, calls) = served("click-out");
    let (status, detail) = refusal(
        super::click_route(
            State(state(&home)),
            device_headers(),
            Path("click-out".into()),
            Json(ClickBody { x: 9000, y: 10, button: "left".into() }),
        )
        .await,
    );
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(detail.contains("outside the 1160×693 page"), "{detail}");
    assert!(called(&calls, "Input.dispatchMouseEvent").is_empty(), "nothing was clicked");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn type_inserts_text_and_says_where_it_went() {
    let (home, calls) = served("type-bot");
    let answer = body(
        super::type_route(
            State(state(&home)),
            device_headers(),
            Path("type-bot".into()),
            Json(TypeBody { text: "hello".into() }),
        )
        .await,
    );
    assert_eq!(answer["typed"], json!(5));
    assert_eq!(answer["focused"]["name"], json!("q"));
    let inserted = called(&calls, "Input.insertText");
    assert_eq!(inserted.len(), 1);
    assert_eq!(inserted[0]["text"], json!("hello"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn keys_sends_a_press_and_a_release_with_the_modifier() {
    let (home, calls) = served("keys-bot");
    let answer = body(
        super::keys_route(
            State(state(&home)),
            device_headers(),
            Path("keys-bot".into()),
            Json(KeysBody { combo: "ctrl+l".into() }),
        )
        .await,
    );
    assert_eq!(answer["events"], json!(2));
    let events = called(&calls, "Input.dispatchKeyEvent");
    assert_eq!(events.len(), 2);
    assert_eq!(events[0]["key"], json!("l"));
    assert_eq!(events[0]["modifiers"], json!(2));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn eval_returns_a_real_value_from_the_page() {
    let (home, _) = served("eval-bot");
    let answer = body(
        super::eval_route(
            State(state(&home)),
            device_headers(),
            Path("eval-bot".into()),
            Json(EvalBody { expression: "document.title".into() }),
        )
        .await,
    );
    assert_eq!(answer["value"], json!("Example Domain"));
    let _ = std::fs::remove_dir_all(&home);
}

// ---- fill: the value never leaves the host -----------------------------------------------------

#[tokio::test]
async fn fill_types_the_stored_secret_and_answers_without_it() {
    let (home, calls) = served("fill-bot");
    let st = state(&home);
    crate::secrets::put(&st, "doctolib.de/password", "correct horse battery staple").expect("stored");
    let answer = body(
        super::fill_route(
            State(st),
            device_headers(),
            Path("fill-bot".into()),
            Json(FillBody {
                selector: Some("#pw".into()),
                role: None,
                item: "doctolib.de".into(),
                field: "password".into(),
            }),
        )
        .await,
    );
    assert_eq!(answer["filled"], json!(true));
    assert_eq!(answer["target"]["type"], json!("password"));
    assert_eq!(answer["item"], json!("doctolib.de"));
    assert_eq!(answer["valueReturned"], json!(false));
    // The value went to the page and nowhere else: not to the caller…
    let rendered = answer.to_string();
    assert!(!rendered.contains("correct horse"), "the response carried the secret: {rendered}");
    // …and the page received it through `Input.insertText`, which is the design.
    let inserted = called(&calls, "Input.insertText");
    assert_eq!(inserted.len(), 1);
    assert_eq!(inserted[0]["text"], json!("correct horse battery staple"));
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn fill_names_the_missing_item_and_field_and_never_a_value() {
    let (home, _) = served("fill-missing");
    let (status, detail) = refusal(
        super::fill_route(
            State(state(&home)),
            device_headers(),
            Path("fill-missing".into()),
            Json(FillBody {
                selector: None,
                role: Some("password".into()),
                item: "example.com".into(),
                field: "password".into(),
            }),
        )
        .await,
    );
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(detail.contains("example.com/password"), "{detail}");
    assert!(detail.contains("no stored secret named"), "{detail}");
    assert!(detail.contains("never receives"), "it must say who holds the value: {detail}");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn after_a_fill_eval_will_not_read_a_field_value_back() {
    let (home, _) = served("guard-bot");
    let st = state(&home);
    crate::secrets::put(&st, "example.com/password", "hunter2").expect("stored");
    body(
        super::fill_route(
            State(st),
            device_headers(),
            Path("guard-bot".into()),
            Json(FillBody {
                selector: Some("#pw".into()),
                role: None,
                item: "example.com".into(),
                field: "password".into(),
            }),
        )
        .await,
    );
    let (status, detail) = refusal(
        super::eval_route(
            State(state(&home)),
            device_headers(),
            Path("guard-bot".into()),
            Json(EvalBody { expression: "document.querySelector('#pw').value".into() }),
        )
        .await,
    );
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(detail.contains("refused"), "{detail}");
    assert!(!detail.contains("hunter2"), "{detail}");
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn the_eval_guard_only_covers_value_reads() {
    assert!(reads_a_field_value("document.querySelector('#pw').value"));
    assert!(reads_a_field_value("el.getAttribute(\"value\")"));
    assert!(reads_a_field_value("x['value']"));
    assert!(!reads_a_field_value("document.body.innerText"));
    assert!(!reads_a_field_value("document.title"));
    assert!(!reads_a_field_value("document.forms.length"));
}

// ---- the pieces that do not need a browser -----------------------------------------------------

#[test]
fn the_identity_shim_removes_the_documented_headless_tells() {
    for needle in ["webdriver", "plugins", "mimeTypes", "chrome.runtime", "permissions", "%LANG%"] {
        assert!(STEALTH_JS.contains(needle), "the shim no longer mentions {needle}");
    }
}

#[test]
fn the_window_is_inset_from_the_screen_so_the_desktop_stays_visible() {
    assert_eq!(window_for("1440x900"), (1160, 720));
    assert_eq!(window_for("1920x1080"), (1640, 900));
    // Never smaller than something that can render a page.
    assert_eq!(window_for("800x600"), (800, 600));
    assert_eq!(window_for("nonsense"), (1160, 720));
}

#[test]
fn a_locale_is_normalised_the_way_a_desktop_browser_writes_it() {
    std::env::set_var("DUNE_BROWSER_LOCALE", "de_DE.UTF-8");
    assert_eq!(locale(), "de-DE");
    std::env::set_var("DUNE_BROWSER_LOCALE", "C");
    assert_eq!(locale(), "en-US");
    std::env::remove_var("DUNE_BROWSER_LOCALE");
}

#[test]
fn a_fill_needs_a_selector_or_a_role_and_quotes_the_selector() {
    let quoted = focus_js(Some("#a[data-x=\"y\"]"), None).expect("a selector");
    assert!(quoted.contains("\"#a[data-x=\\\"y\\\"]\""), "the selector must be a JSON string: {quoted}");
    let role = focus_js(None, Some("password")).expect("a role");
    // The role becomes a plain selector inside the JS: `input[type="password"]`, quoted once, as
    // the JS string is single-quoted.
    assert!(role.contains("input[type=\"password\"]"), "{role}");
    let error = focus_js(None, Some("nickname")).expect_err("not a role");
    assert!(error.contains("username, password, otp"), "{error}");
    assert!(focus_js(None, None).is_err());
}

#[test]
fn file_urls_are_confined_to_the_bots_desktop_directory() {
    let home = std::env::temp_dir().join(format!("dunebot-urls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(desktop::dir(&home, "urls-bot")).unwrap();
    let inside = desktop::dir(&home, "urls-bot").join("start.html");
    std::fs::write(&inside, b"x").unwrap();
    assert!(allowed_url(&home, "urls-bot", &format!("file://{}", inside.display())).is_ok());
    assert!(allowed_url(&home, "urls-bot", "file:///etc/passwd").is_err());
    assert!(allowed_url(&home, "urls-bot", "https://example.com/").is_ok());
    assert!(allowed_url(&home, "urls-bot", "about:blank").is_ok());
    assert!(allowed_url(&home, "urls-bot", "").is_err());
    let _ = std::fs::remove_dir_all(&home);
}

#[tokio::test]
async fn a_route_on_another_backend_says_which() {
    let home = crate::test_support::scratch("bot-browser-backend");
    let mut st = crate::test_support::state(&home);
    st.display_backend = Backend::Engine;
    let (status, detail) = refusal(super::status(State(Arc::new(st)), device_headers(), Path("anybot".into())).await);
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(detail.contains("engine or container"), "{detail}");
    let _ = std::fs::remove_dir_all(&home);
}
