//! A very small CDP client — enough to drive one Chromium page over loopback.
//!
//! The bot's computer bakes a real Chromium into the `full` image and the bot drives it through
//! `bot_browser.rs`. That module needs exactly two protocol surfaces, and neither is worth a
//! dependency:
//!
//! * **HTTP**, for the small JSON index Chromium publishes: `GET /json/version` (the browser's own
//!   UA and protocol version) and `GET /json/list` (the page targets, each with the socket that
//!   drives it).
//! * **WebSocket**, for the DevTools protocol itself: one text frame out (`{id, method, params}`),
//!   one text frame back (`{id, result}`), and events in between that this client drops.
//!
//! So this speaks both by hand over a `TcpStream`, the same way `rfb.rs` speaks RFB: blocking,
//! fixed buffers, a read timeout, and no runtime of its own. The alternative — a Node driver — is
//! the one thing this image exists not to have (`Tests/test_rust_first.py`), and a driver crate
//! would be a second protocol implementation inside the daemon for no gain over 300 lines here.
//!
//! What it deliberately does not do: TLS (CDP here is loopback-only and never exposed), protocol
//! extensions, permessage-deflate (Chromium accepts its absence), or sessions — every call dials the
//! **page's** socket from `/json/list`, so `Page.*`/`Runtime.*`/`Input.*` are flat method names and
//! there is no target attachment to get wrong.
//!
//! Every read is bounded: a browser that stops answering produces one sentence about the timeout,
//! never a request thread that hangs forever.

use base64::Engine as _;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

/// Longest a single CDP round trip may take. Navigate waits for a load event in the route above this,
/// so this covers one call, not a page load.
const CALL_TIMEOUT: Duration = Duration::from_secs(25);
/// Dial timeout for the loopback socket. A refused connection is the whole of "chromium is gone".
const CONNECT_TIMEOUT: Duration = Duration::from_millis(2000);

/// One page target from `/json/list`, cut down to what a caller uses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub url: String,
    /// `/devtools/page/<id>` — the path this client dials for that target.
    pub ws_path: String,
}

/// `GET /json/list`, parsed. `Err` means chromium is not answering at all.
pub fn targets(port: u16) -> Result<Vec<Target>, String> {
    let body = http_json(port, "/json/list")?;
    let list = body.as_array().ok_or_else(|| "chromium's /json/list was not a list".to_string())?;
    Ok(list
        .iter()
        .filter_map(|entry| {
            let ws = entry.get("webSocketDebuggerUrl").and_then(Value::as_str)?;
            // `ws://127.0.0.1:9222/devtools/page/ABC` -> `/devtools/page/ABC`.
            let path = ws
                .split_once("://")
                .map(|(_, rest)| rest)
                .unwrap_or(ws)
                .split_once('/')
                .map(|(_, tail)| format!("/{tail}"))
                .unwrap_or_else(|| "/".to_string());
            Some(Target {
                id: entry.get("id").and_then(Value::as_str).unwrap_or_default().to_string(),
                kind: entry.get("type").and_then(Value::as_str).unwrap_or_default().to_string(),
                title: entry.get("title").and_then(Value::as_str).unwrap_or_default().to_string(),
                url: entry.get("url").and_then(Value::as_str).unwrap_or_default().to_string(),
                ws_path: path,
            })
        })
        .collect())
}

/// The first real page: Chromium also lists service workers and devtools targets.
pub fn page(port: u16) -> Result<Target, String> {
    let all = targets(port)?;
    all.iter()
        .find(|target| target.kind == "page" && !target.url.starts_with("devtools://"))
        .cloned()
        .ok_or_else(|| "chromium is running but has no page target".to_string())
}

/// `GET /json/version` — the browser's own identity, used for the UA the desktop presents.
pub fn version(port: u16) -> Result<Value, String> {
    http_json(port, "/json/version")
}

/// Is anything speaking CDP on this port? The cheapest "chromium is alive" probe.
pub fn alive(port: u16) -> bool {
    version(port).is_ok()
}

/// One `GET` on a loopback port, answered as JSON. Content-Length only: Chromium's index endpoints
/// send it, and a chunked fallback here would be a second HTTP parser nobody asked for.
pub fn http_json(port: u16, path: &str) -> Result<Value, String> {
    let mut stream = connect(port)?;
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAccept: application/json\r\n\
         Connection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .map_err(|e| format!("cannot write to chromium on 127.0.0.1:{port}: {e}"))?;
    let mut response = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                response.extend_from_slice(&buffer[..n]);
                if let Some(head) = header_end(&response) {
                    if let Some(length) = content_length(&response[..head]) {
                        if response.len() >= head + length {
                            break;
                        }
                    }
                }
                if response.len() > 8 * 1024 * 1024 {
                    return Err("chromium's index answer was larger than 8 MiB".to_string());
                }
            }
            Err(e) => return Err(format!("cannot read chromium's index on 127.0.0.1:{port}: {e}")),
        }
    }
    let head = header_end(&response).ok_or_else(|| "chromium sent no HTTP header".to_string())?;
    let status = String::from_utf8_lossy(&response[..head])
        .lines()
        .next()
        .unwrap_or_default()
        .to_string();
    if !status.contains("200") {
        return Err(format!("chromium answered `{status}` on {path}"));
    }
    let body = &response[head..];
    serde_json::from_slice(body).map_err(|e| format!("chromium's answer on {path} was not JSON: {e}"))
}

fn connect(port: u16) -> Result<TcpStream, String> {
    let stream = TcpStream::connect_timeout(
        &std::net::SocketAddr::from(([127, 0, 0, 1], port)),
        CONNECT_TIMEOUT,
    )
    .map_err(|e| format!("nothing is listening for the bot browser on 127.0.0.1:{port}: {e}"))?;
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(CALL_TIMEOUT));
    let _ = stream.set_write_timeout(Some(CALL_TIMEOUT));
    Ok(stream)
}

fn header_end(response: &[u8]) -> Option<usize> {
    response.windows(4).position(|w| w == b"\r\n\r\n").map(|at| at + 4)
}

fn content_length(head: &[u8]) -> Option<usize> {
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("content-length:") {
            return rest.trim().parse().ok();
        }
    }
    None
}

/// One DevTools socket, for one page target. Dropped after each route: a page socket is cheap, and a
/// shared one would need reconnect logic for the case where the browser restarted under us.
pub struct Page {
    stream: TcpStream,
    next_id: i64,
}

impl Page {
    /// Dial the page target's socket and finish the WebSocket handshake.
    pub fn open(port: u16) -> Result<Self, String> {
        let target = page(port)?;
        Self::open_path(port, &target.ws_path)
    }

    /// The same, for a path already known (tests dial a fake server this way).
    pub fn open_path(port: u16, path: &str) -> Result<Self, String> {
        let mut stream = connect(port)?;
        let key = base64::engine::general_purpose::STANDARD
            .encode(crate::auth::random_token(16).as_bytes());
        let request = format!(
            "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        stream
            .write_all(request.as_bytes())
            .map_err(|e| format!("cannot ask chromium to upgrade {path}: {e}"))?;
        let mut head = Vec::new();
        let mut byte = [0u8; 1];
        while header_end(&head).is_none() {
            if head.len() > 16 * 1024 {
                return Err("chromium's WebSocket handshake was longer than 16 KiB".to_string());
            }
            match stream.read(&mut byte) {
                Ok(0) => return Err("chromium closed the socket during the WebSocket handshake".to_string()),
                Ok(_) => head.push(byte[0]),
                Err(e) => return Err(format!("cannot read chromium's WebSocket handshake: {e}")),
            }
        }
        let text = String::from_utf8_lossy(&head).to_string();
        if !text.starts_with("HTTP/1.1 101") {
            let status = text.lines().next().unwrap_or_default().to_string();
            return Err(format!("chromium refused the WebSocket upgrade on {path}: {status}"));
        }
        Ok(Self { stream, next_id: 1 })
    }

    /// One `method` with `params`, answered with `result`. Events that arrive in between are dropped:
    /// this client never subscribes to anything it needs to see.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let id = self.next_id;
        self.next_id += 1;
        let frame = json!({ "id": id, "method": method, "params": params });
        self.send_text(&frame.to_string())?;
        let deadline = Instant::now() + CALL_TIMEOUT;
        loop {
            if Instant::now() >= deadline {
                return Err(format!("chromium did not answer `{method}` within {} s", CALL_TIMEOUT.as_secs()));
            }
            let (opcode, payload) = self.read_frame()?;
            match opcode {
                // Text: a reply or an event.
                0x1 => {
                    let Ok(value) = serde_json::from_slice::<Value>(&payload) else { continue };
                    if value.get("id").and_then(Value::as_i64) != Some(id) {
                        // An event (or an answer to a call this socket never made). Not ours.
                        continue;
                    }
                    if let Some(error) = value.get("error") {
                        let message = error
                            .get("message")
                            .and_then(Value::as_str)
                            .unwrap_or("no message");
                        return Err(format!("chromium refused `{method}`: {message}"));
                    }
                    return Ok(value.get("result").cloned().unwrap_or(Value::Null));
                }
                0x9 => self.send_frame(0xA, &payload)?,
                0x8 => return Err(format!("chromium closed the debugging socket during `{method}`")),
                _ => {}
            }
        }
    }

    /// `Runtime.evaluate` with `returnByValue`, awaited: the value a bot asked for, as JSON.
    ///
    /// `awaitPromise` is on because `fetch(…)`-style expressions are the natural thing to write, and
    /// a function body is evaluated as an expression by wrapping it — `(() => 1)()` is what callers
    /// send; this does not guess at `function` syntax.
    pub fn eval(&mut self, expression: &str) -> Result<Value, String> {
        let result = self.call(
            "Runtime.evaluate",
            json!({
                "expression": expression,
                "returnByValue": true,
                "awaitPromise": true,
                "userGesture": true,
                "allowUnsafeEvalBlockedByCSP": true,
            }),
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details
                .get("exception")
                .and_then(|e| e.get("description"))
                .or_else(|| details.get("text"))
                .and_then(Value::as_str)
                .unwrap_or("the expression threw");
            return Err(format!("the page threw: {text}"));
        }
        let value = result
            .get("result")
            .cloned()
            .ok_or_else(|| "Runtime.evaluate answered without a result".to_string())?;
        // `{type:"undefined"}` is a real answer; a value is only absent when the page returned one.
        Ok(value.get("value").cloned().unwrap_or_else(|| json!(null)))
    }

    /// `Page.captureScreenshot`, decoded: the PNG bytes and the size the PNG itself declares.
    ///
    /// The size comes from IHDR rather than from a separate layout call, so the numbers a caller
    /// compares against are the image's own.
    pub fn screenshot(&mut self) -> Result<(Vec<u8>, u16, u16), String> {
        let result = self.call(
            "Page.captureScreenshot",
            json!({ "format": "png", "captureBeyondViewport": false }),
        )?;
        let encoded = result
            .get("data")
            .and_then(Value::as_str)
            .ok_or_else(|| "Page.captureScreenshot answered without data".to_string())?;
        let png = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| format!("the screenshot was not valid base64: {e}"))?;
        let (width, height) = png_size(&png)
            .ok_or_else(|| "the screenshot was not a PNG".to_string())?;
        Ok((png, width, height))
    }

    fn send_text(&mut self, text: &str) -> Result<(), String> {
        self.send_frame(0x1, text.as_bytes())
    }

    fn send_frame(&mut self, opcode: u8, payload: &[u8]) -> Result<(), String> {
        let mut frame = Vec::with_capacity(payload.len() + 14);
        frame.push(0x80 | opcode);
        let mask = [0x37u8, 0x91, 0x42, 0xC5];
        if payload.len() < 126 {
            frame.push(0x80 | payload.len() as u8);
        } else if payload.len() <= u16::MAX as usize {
            frame.push(0x80 | 126);
            frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
        } else {
            frame.push(0x80 | 127);
            frame.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        }
        frame.extend_from_slice(&mask);
        frame.extend(payload.iter().enumerate().map(|(i, byte)| byte ^ mask[i % 4]));
        self.stream
            .write_all(&frame)
            .map_err(|e| format!("cannot write to chromium's debugging socket: {e}"))
    }

    fn read_frame(&mut self) -> Result<(u8, Vec<u8>), String> {
        let mut assembled: Option<(u8, Vec<u8>)> = None;
        loop {
            let mut head = [0u8; 2];
            self.read_exact(&mut head)?;
            let fin = head[0] & 0x80 != 0;
            let opcode = head[0] & 0x0F;
            let masked = head[1] & 0x80 != 0;
            let short = (head[1] & 0x7F) as usize;
            let length = match short {
                126 => {
                    let mut two = [0u8; 2];
                    self.read_exact(&mut two)?;
                    u16::from_be_bytes(two) as usize
                }
                127 => {
                    let mut eight = [0u8; 8];
                    self.read_exact(&mut eight)?;
                    let value = u64::from_be_bytes(eight);
                    usize::try_from(value).map_err(|_| "a WebSocket frame was too large".to_string())?
                }
                other => other,
            };
            if length > 64 * 1024 * 1024 {
                return Err("a WebSocket frame from chromium was larger than 64 MiB".to_string());
            }
            let mask = if masked {
                let mut four = [0u8; 4];
                self.read_exact(&mut four)?;
                Some(four)
            } else {
                None
            };
            let mut payload = vec![0u8; length];
            self.read_exact(&mut payload)?;
            if let Some(mask) = mask {
                for (i, byte) in payload.iter_mut().enumerate() {
                    *byte ^= mask[i % 4];
                }
            }
            match (opcode, &mut assembled) {
                // A whole message in one frame — the normal case.
                (_, None) if fin => return Ok((opcode, payload)),
                // First fragment.
                (_, None) => assembled = Some((opcode, payload)),
                // Continuation of the message being assembled.
                (0x0, Some((first, buffer))) => {
                    buffer.extend_from_slice(&payload);
                    if fin {
                        return Ok((*first, std::mem::take(buffer)));
                    }
                }
                // A control frame in the middle of a fragmented message: handled by the caller, and
                // the message so far is left alone.
                (0x9 | 0xA, Some(_)) => return Ok((opcode, payload)),
                _ => return Err("chromium sent a WebSocket frame out of sequence".to_string()),
            }
        }
    }

    fn read_exact(&mut self, buffer: &mut [u8]) -> Result<(), String> {
        self.stream
            .read_exact(buffer)
            .map_err(|e| format!("chromium's debugging socket went quiet: {e}"))
    }
}

/// `(width, height)` from a PNG's IHDR, or `None` when the bytes are not a PNG.
pub fn png_size(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() < 24 || &bytes[..8] != b"\x89PNG\r\n\x1a\n" || &bytes[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((u16::try_from(width).ok()?, u16::try_from(height).ok()?))
}

/// One `Input.dispatchKeyEvent` pair for a combo like `ctrl+l`, `Enter`, `F5`.
///
/// `key`, `code`, `windowsVirtualKeyCode` and the modifier mask are the four things Chromium needs to
/// treat this as a real keystroke; a `keyDown` alone leaves a modifier held, so both halves are sent
/// and the modifiers are released in `keyUp`, which is what a keyboard does.
pub fn key_events(combo: &str) -> Result<Vec<Value>, String> {
    let mut parts: Vec<&str> = combo.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("a key combo needs at least one key (for example `ctrl+l` or `Enter`)".to_string());
    }
    let key = parts.pop().expect("non-empty");
    let mut modifiers = 0u32;
    for modifier in &parts {
        modifiers |= match modifier.to_ascii_lowercase().as_str() {
            "alt" | "option" => 1,
            "ctrl" | "control" => 2,
            "meta" | "cmd" | "command" | "super" => 4,
            "shift" => 8,
            other => return Err(format!("`{other}` is not a modifier: use alt, ctrl, meta or shift")),
        };
    }
    let (name, code, virtual_key, text) = describe_key(key)?;
    let down = json!({
        "type": "keyDown",
        "key": name,
        "code": code,
        "windowsVirtualKeyCode": virtual_key,
        "nativeVirtualKeyCode": virtual_key,
        "modifiers": modifiers,
        "text": if modifiers == 0 { text } else { String::new() },
        "autoRepeat": false,
    });
    let up = json!({
        "type": "keyUp",
        "key": name,
        "code": code,
        "windowsVirtualKeyCode": virtual_key,
        "nativeVirtualKeyCode": virtual_key,
        "modifiers": 0,
    });
    Ok(vec![down, up])
}

/// `(key, code, windowsVirtualKeyCode, text)` for one key name.
fn describe_key(key: &str) -> Result<(String, String, u32, String), String> {
    let lower = key.to_ascii_lowercase();
    let named = match lower.as_str() {
        "enter" | "return" => Some(("Enter", "Enter", 13u32, "\r")),
        "tab" => Some(("Tab", "Tab", 9, "\t")),
        "escape" | "esc" => Some(("Escape", "Escape", 27, "")),
        "backspace" => Some(("Backspace", "Backspace", 8, "")),
        "delete" => Some(("Delete", "Delete", 46, "")),
        "space" => Some((" ", "Space", 32, " ")),
        "arrowup" | "up" => Some(("ArrowUp", "ArrowUp", 38, "")),
        "arrowdown" | "down" => Some(("ArrowDown", "ArrowDown", 40, "")),
        "arrowleft" | "left" => Some(("ArrowLeft", "ArrowLeft", 37, "")),
        "arrowright" | "right" => Some(("ArrowRight", "ArrowRight", 39, "")),
        "home" => Some(("Home", "Home", 36, "")),
        "end" => Some(("End", "End", 35, "")),
        "pageup" => Some(("PageUp", "PageUp", 33, "")),
        "pagedown" => Some(("PageDown", "PageDown", 34, "")),
        _ => None,
    };
    if let Some((name, code, vk, text)) = named {
        return Ok((name.to_string(), code.to_string(), vk, text.to_string()));
    }
    if let Some(number) = lower.strip_prefix('f').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=12).contains(&number) {
            return Ok((format!("F{number}"), format!("F{number}"), 111 + number, String::new()));
        }
    }
    let mut chars = key.chars();
    if let (Some(only), None) = (chars.next(), chars.next()) {
        let upper = only.to_ascii_uppercase();
        if only.is_ascii_lowercase() {
            // A printable key carries its own text, so a bare `keys {"combo":"a"}` types an `a` and a
            // page's `keydown` handler sees the same stroke.
            return Ok((only.to_string(), format!("Key{upper}"), upper as u32, only.to_string()));
        }
        if only.is_ascii_digit() {
            return Ok((only.to_string(), format!("Digit{only}"), only as u32, only.to_string()));
        }
        return Ok((only.to_string(), "Unidentified".to_string(), 0, String::new()));
    }
    Err(format!("`{key}` is not a key this client knows: use a letter, a digit, F1-F12 or a named key"))
}

/// The events for a single printable character, as `Input.insertText` — the same path `type` uses.
///
/// Letters reach the page through [`key_events`] even though they carry no `text`, because a page that
/// listens for `keydown` (a shortcut, a search box) must still see the key; `type` is the route that
/// puts text into a field, and it uses `insertText`.
pub fn text_input(text: &str) -> Value {
    json!({ "text": text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pngs_size_is_read_from_its_own_header() {
        // The 1x1 PNG every test fixture uses, hand-built: signature, IHDR with 1 and 1.
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&7u32.to_be_bytes());
        png.extend_from_slice(&900u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        assert_eq!(png_size(&png), Some((7, 900)));
        assert_eq!(png_size(b"\x89PNG\r\n\x1a\nnot an ihdr at all"), None);
        assert_eq!(png_size(b"GIF89a"), None);
    }

    #[test]
    fn key_combos_become_a_press_and_a_release() {
        let events = key_events("ctrl+l").expect("a modifier and a key");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0]["type"], "keyDown");
        assert_eq!(events[0]["key"], "l");
        assert_eq!(events[0]["code"], "KeyL");
        assert_eq!(events[0]["windowsVirtualKeyCode"], 76);
        assert_eq!(events[0]["modifiers"], 2, "ctrl");
        assert_eq!(events[1]["type"], "keyUp");
        assert_eq!(events[1]["modifiers"], 0, "a release holds nothing down");

        let enter = key_events("Enter").expect("a named key");
        assert_eq!(enter[0]["key"], "Enter");
        assert_eq!(enter[0]["text"], "\r");
        let shifted = key_events("shift+Tab").expect("shift is a modifier");
        assert_eq!(shifted[0]["modifiers"], 8);
        let function = key_events("F5").expect("function keys");
        assert_eq!(function[0]["windowsVirtualKeyCode"], 116);
    }

    #[test]
    fn a_key_that_does_not_exist_is_refused_in_a_sentence() {
        let error = key_events("hyper+nope").expect_err("hyper is not a modifier");
        assert!(error.contains("hyper"), "{error}");
        assert!(key_events("").is_err());
        let error = key_events("ctrl+CommandOrControl").expect_err("not a key name");
        assert!(error.contains("CommandOrControl"), "{error}");
    }
}
