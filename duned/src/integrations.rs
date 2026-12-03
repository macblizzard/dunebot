//! Integrations: connect the owner's Google accounts to this host through Composio.
//!
//! The app taps Connect, this service asks Composio for a **hosted** sign-in link, and the browser
//! opens Composio's own page — sign-in, consent and "you're connected" all happen there. The project
//! key never leaves this host and never reaches the app, the same rule as the login cards.
//!
//! Composio's model, which is what makes one key serve many people: an **auth config** is a per-toolkit
//! blueprint (Composio manages the OAuth app), and a **connected account** is one owner's grant,
//! addressed by `user_id`.
//!
//! ```text
//! GET  /v1/integrations                     -> {configured, user, services[]}
//! POST /v1/integrations/{slug}/connect       {alias?} -> {url}
//! GET  /v1/integrations/{slug}/tools?limit&cursor&offset
//!                                            -> {tools:[{slug,name,description,input_parameters}],
//!                                                limit, offset, returned, total?, has_more,
//!                                                complete, next_cursor?}
//! POST /v1/integrations/{slug}/alias         {alias, account_id?}
//! POST /v1/integrations/{slug}/disconnect    {account_id?}
//! POST /v1/integrations/run                  {tool_slug | tool, arguments, account_id?}
//! GET  /v1/integrations/{slug}/key-fields    -> {slug, fields:[{name,label,required,secret}]}
//! POST /v1/integrations/{slug}/key-connect   {values} -> {ok, account_id, status}
//!
//! `tool_slug` is the canonical field on `run`; `tool` is accepted as an alias because the first
//! shipped script sent it and every documented call then answered 422. The tool listing is paged —
//! a bare 50-row answer hid working tools such as GitHub's repositories call — and each row carries
//! Composio's own input schema so a bot does not guess `owner`/`repo` before a write.
//! GET|POST|DELETE /v1/integrations/composio   -> the project key, masked (see `integration_keys`)
//! GET|POST|DELETE /v1/integrations/tailscale  -> a tailnet API key, masked
//! ```
//!
//! `connected` is derived from the account list rather than trusted from Composio, and **every** active
//! account is returned: showing only the first made a second Gmail invisible and made Disconnect revoke
//! whichever it happened to find.
//!
//! The key is resolved by `integration_keys`: one written from an app under
//! `<state>/integrations/composio.key` wins, then `DUNE_COMPOSIO_API_KEY` (or the older
//! `COMPOSIO_API_KEY`), then the host's `.env`, then the old `/etc/dune/composio.key` path. The
//! status answer names which one is in force and never the value.

use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::{Arc, OnceLock};

type Fail = (StatusCode, Json<Value>);

const API: &str = "https://backend.composio.dev/api/v3.1";
const TIMEOUT_SECS: u64 = 20;
const DEFAULT_USER: &str = "dune-owner";
const USER_AGENT: &str = "duned/1.0";

/// Rows per tool-listing answer when the caller does not ask. Fifty is a readable screen, not a cap.
const TOOLS_DEFAULT_LIMIT: usize = 50;
/// The most this route will return in one answer. Composio's own page limit is 1000; 200 keeps a
/// bot's context small while still making a 130-tool toolkit visible in one call. Asking for more
/// is refused with 422 rather than silently clamped, so a caller never believes it saw everything.
const TOOLS_MAX_LIMIT: usize = 200;
/// How far `offset`/`cursor` may walk. Composio pages the catalogue itself, so every listing is
/// fetched from the start and sliced; this bound keeps one request from issuing a hundred calls.
const TOOLS_MAX_OFFSET: usize = 10_000;
/// Composio's own ceiling for one `/tools` page (documented `limit` max).
const COMPOSIO_MAX_PAGE: usize = 1000;

/// What the Integrations screen offers, in the order the app shows them.
///
/// The last two are the key-based pair: their only Composio scheme is an API key, so they are the
/// rows `key_based` is true for and the ones `key-fields`/`key-connect` serve below.
const CATALOG: [(&str, &str, &str); 9] = [
    ("gmail", "Gmail", "Read, search and send mail"),
    ("googlecalendar", "Google Calendar", "See and change your calendar"),
    ("googledrive", "Google Drive", "Find and open files"),
    ("googledocs", "Google Docs", "Read and write documents"),
    ("googlesheets", "Google Sheets", "Read and edit spreadsheets"),
    ("googlemaps", "Google Maps", "Places, directions and distance"),
    // GitHub joins the OAuth toolkits rather than getting a key field: Composio holds the OAuth
    // app, so one Connect press opens GitHub's own consent page and the token lives at Composio,
    // never here. Adding it to this table is the whole change — `services` below turns every row
    // into the same card the Google toolkits get.
    ("github", "GitHub", "Repos, issues and pull requests"),
    ("cloudflare", "Cloudflare", "DNS, cache and Workers"),
    ("vercel", "Vercel", "Deployments, domains and projects"),
];

fn bad(status: StatusCode, msg: impl Into<String>) -> Fail {
    (status, Json(json!({"detail": msg.into()})))
}

struct Composio {
    key: String,
    user: String,
    client: reqwest::Client,
    /// Where the API lives. Production is `API`; a test points this at a loopback stub so the
    /// status mapping is exercised through a real socket rather than mocked away.
    base: String,
}

/// A non-2xx or malformed answer from Composio, with the status and the message it gave.
///
/// `call` keeps its old `String` surface for routes whose failure is one sentence, but anything
/// that must tell an unknown tool from an upstream refusal needs both halves: a 404 for a tool slug
/// that does not exist and a 404 for an account Composio will not use are the same status and
/// different mistakes.
#[derive(Debug, Clone)]
struct Upstream {
    status: u16,
    message: String,
}

/// One HTTP client for every Composio call. Cheap to clone (it is an `Arc` inside) and useless to
/// rebuild per request.
fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(TIMEOUT_SECS))
            .build()
            .unwrap_or_default()
    })
}

fn env_or_file(name: &str, text: &str) -> String {
    if let Ok(v) = std::env::var(name) {
        if !v.trim().is_empty() {
            return v.trim().to_string();
        }
    }
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim() == name {
                return v.trim().trim_matches('"').trim_matches('\'').to_string();
            }
        }
    }
    String::new()
}

/// The Composio client for the key **in force right now**.
///
/// This used to be a `OnceLock`, which froze whichever key existed at the first call — a key typed
/// into the Integrations panel afterwards never took effect until the daemon restarted, and a key
/// removed kept being used. The resolution itself lives in `integration_keys` (`stored` →
/// `environment` → `.env` → the old `/etc/dune/composio.key`) and names the source that won.
fn composio(st: &AppState) -> Composio {
    let key = crate::integration_keys::resolve(st, crate::integration_keys::COMPOSIO)
        .map(|(value, _)| value)
        .unwrap_or_default();
    // `host_env` owns the location: `DUNE_HOME/.env` first, then the engine home's own, then its
    // parent. A missing file is an empty text, which `env_or_file` already models.
    let env_text = crate::host_env::read_text(&st.engine_home);
    let user = env_or_file("DUNE_COMPOSIO_USER_ID", &env_text);
    Composio {
        key,
        user: if user.is_empty() { DEFAULT_USER.to_string() } else { user },
        client: client().clone(),
        base: API.to_string(),
    }
}

impl Composio {
    fn configured(&self) -> bool {
        !self.key.is_empty()
    }

    async fn call_detailed(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Upstream> {
        if !self.configured() {
            return Err(Upstream { status: 503, message: "no Composio key on this host".to_string() });
        }
        let url = format!("{}{path}", self.base);
        let mut request = self
            .client
            .request(
                reqwest::Method::from_bytes(method.as_bytes())
                    .map_err(|_| Upstream { status: 500, message: "bad method".to_string() })?,
                &url,
            )
            .header("x-api-key", &self.key)
            .header(reqwest::header::USER_AGENT, USER_AGENT)
            .header(reqwest::header::ACCEPT, "application/json");
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(|e| Upstream {
            status: 503,
            message: format!("Composio unreachable: {e}"),
        })?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(Upstream { status: status.as_u16(), message: upstream_message(&text, status) });
        }
        serde_json::from_str(&text).map_err(|_| Upstream {
            status: 502,
            message: "Composio returned something that is not JSON".to_string(),
        })
    }

    /// The one-sentence form most routes want. The status is already folded into a `StatusCode`
    /// by the caller, so a failure here is only ever reported as a sentence plus that caller's
    /// choice of code.
    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        self.call_detailed(method, path, body).await.map_err(|e| e.message)
    }

    /// Items out of either shape Composio uses: `{items:[…]}` or a bare list.
    async fn items(&self, path: &str) -> Result<Vec<Value>, String> {
        let reply = self.call("GET", path, None).await?;
        Ok(items_of(&reply))
    }

    /// One toolkit's tools, fetched from the start up to `want` rows.
    ///
    /// Composio pages with an opaque cursor and no offset, so the route fetches enough rows to
    /// cover the caller's window and slices that. `next` and `total` are carried out unchanged so
    /// the answer can say truthfully whether the window is the whole catalogue.
    async fn tools_up_to(&self, slug: &str, want: usize) -> Result<ToolBatch, String> {
        let mut collected: Vec<Value> = Vec::new();
        let mut cursor: Option<String> = None;
        let mut next: Option<String> = None;
        let mut total: Option<u64> = None;
        loop {
            let remaining = want.saturating_sub(collected.len());
            if remaining == 0 {
                break;
            }
            let page_size = remaining.min(COMPOSIO_MAX_PAGE);
            let mut path = format!(
                "/tools?toolkit_slug={}&limit={}",
                urlencoding::encode(slug),
                page_size
            );
            if let Some(cursor) = &cursor {
                path.push_str(&format!("&cursor={}", urlencoding::encode(cursor)));
            }
            let reply = self.call("GET", &path, None).await?;
            if let Some(value) = reply.get("total_items").and_then(Value::as_u64) {
                total = Some(value);
            }
            next = reply.get("next_cursor").and_then(Value::as_str).map(str::to_string);
            let page = items_of(&reply);
            let got = page.len();
            collected.extend(page);
            if got == 0 || next.is_none() {
                break;
            }
            cursor = next.clone();
        }
        Ok(ToolBatch { items: collected, next, total })
    }

    /// Whether a tool slug exists at all — the question that turns an upstream 404 into "you typed
    /// the wrong slug" rather than "Composio refused".
    async fn tool_exists(&self, tool: &str) -> Result<bool, Upstream> {
        let path = format!("/tools?tool_slugs={}&limit=1", urlencoding::encode(tool));
        let reply = self.call_detailed("GET", &path, None).await?;
        Ok(items_of(&reply)
            .iter()
            .any(|row| row.get("slug").and_then(Value::as_str) == Some(tool)))
    }

    /// Active accounts, or the reason they could not be read.
    ///
    /// This used to answer `[]` on any failure, which made a Composio that was unreachable or had
    /// refused the key look exactly like an owner who had connected nothing — and every caller
    /// downstream ("nothing is connected for that service") repeated that guess as fact.
    async fn accounts(&self, slug: Option<&str>) -> Result<Vec<Value>, String> {
        let mut path = format!("/connected_accounts?user_id={}", urlencoding::encode(&self.user));
        if let Some(slug) = slug {
            path.push_str(&format!("&toolkit_slug={}", urlencoding::encode(slug)));
        }
        let rows = self.items(&path).await?;
        Ok(rows
            .into_iter()
            .filter(|row| {
                // More than one account per toolkit is normal once a second Gmail exists.
                row.get("status").and_then(|s| s.as_str()).map(|s| s.eq_ignore_ascii_case("active")).unwrap_or(false)
            })
            .filter(|row| match slug {
                None => true,
                Some(slug) => toolkit_of(row) == slug,
            })
            .collect())
    }

    async fn auth_config_id(&self, slug: &str) -> Option<String> {
        let path = format!("/auth_configs?toolkit_slug={}", urlencoding::encode(slug));
        let rows = self.items(&path).await.ok()?;
        for row in rows {
            if toolkit_of(&row) != slug {
                continue;
            }
            match row.get("status").and_then(|s| s.as_str()) {
                None | Some("ENABLED") | Some("enabled") => {}
                _ => continue,
            }
            if let Some(id) = row.get("id").or_else(|| row.get("nanoid")).and_then(|v| v.as_str()) {
                return Some(id.to_string());
            }
        }
        None
    }

    /// The toolkit's blueprint, created with Composio-managed auth when the project has none: asking a
    /// self-hoster to build an OAuth app per service first is the friction this feature removes.
    async fn ensure_auth_config(&self, slug: &str) -> Result<String, String> {
        if let Some(existing) = self.auth_config_id(slug).await {
            return Ok(existing);
        }
        let reply = self.call("POST", "/auth_configs", Some(json!({"toolkit": {"slug": slug}}))).await?;
        let id = reply
            .get("auth_config")
            .and_then(|c| c.get("id"))
            .or_else(|| reply.get("id"))
            .and_then(|v| v.as_str())
            .map(str::to_string);
        id.ok_or_else(|| format!("Composio would not create an auth config for {slug}"))
    }

    async fn connect_link(&self, slug: &str, alias: Option<&str>) -> Result<String, String> {
        let config = self.ensure_auth_config(slug).await?;
        // `allow_multiple` is what makes a second Gmail possible: without it Composio refuses the
        // second connection for the same user and auth config.
        let mut body = json!({"auth_config_id": config, "user_id": self.user, "allow_multiple": true});
        if let Some(alias) = alias {
            body["alias"] = json!(alias);
        }
        let reply = self.call("POST", "/connected_accounts/link", Some(body)).await?;
        reply
            .get("redirect_url")
            .and_then(|u| u.as_str())
            .map(str::to_string)
            .ok_or_else(|| "Composio did not return a link".to_string())
    }

    /// The API_KEY blueprint for a toolkit, created once with no credentials of ours in it.
    ///
    /// `use_custom_auth` is the only type Composio accepts here; without it the request is refused
    /// with "no managed credentials for this toolkit". The key itself is **not** part of the
    /// blueprint — it belongs to the connected account, one per owner.
    async fn key_auth_config(&self, slug: &str) -> Result<String, String> {
        let path = format!("/auth_configs?toolkit_slug={}", urlencoding::encode(slug));
        // A lookup that fails here is not fatal: the POST below may still succeed, and that is the
        // difference between "this project has no key config yet" and "Composio is unreachable".
        if let Ok(rows) = self.items(&path).await {
            for row in rows {
                let scheme = row
                    .get("auth_scheme")
                    .or_else(|| row.get("authScheme"))
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                if scheme == "API_KEY" {
                    if let Some(id) = row.get("id").and_then(|v| v.as_str()) {
                        return Ok(id.to_string());
                    }
                }
            }
        }
        let reply = self
            .call(
                "POST",
                "/auth_configs",
                Some(json!({
                    "toolkit": {"slug": slug},
                    "auth_config": {
                        "type": "use_custom_auth",
                        "authScheme": "API_KEY",
                        "name": format!("dune-{slug}"),
                        "credentials": {},
                    },
                })),
            )
            .await?;
        let created = reply.get("auth_config").unwrap_or(&reply);
        created
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("Composio would not create a key auth config for {slug}"))
    }

    /// What the owner has to supply, as Composio defines it — never guessed here.
    ///
    /// Cloudflare wants a Global API Key *and* the account email; Vercel wants a token and an
    /// optional team id. Hard-coding that list would rot the first time a toolkit changes it.
    async fn key_fields(&self, slug: &str) -> Result<Vec<Value>, String> {
        let config = self.key_auth_config(slug).await?;
        let path = format!("/auth_configs/{}", urlencoding::encode(&config));
        let reply = self.call("GET", &path, None).await?;
        let body = reply.get("auth_config").unwrap_or(&reply);
        let fields = body
            .get("expected_input_fields")
            .and_then(|f| f.as_array())
            .map(|rows| {
                rows.iter()
                    .filter_map(|field| {
                        let name = field.get("name").and_then(|n| n.as_str()).unwrap_or("").trim();
                        if name.is_empty() {
                            return None;
                        }
                        let label = field
                            .get("displayName")
                            .and_then(|l| l.as_str())
                            .map(str::to_string)
                            .unwrap_or_else(|| name.to_string());
                        Some(json!({
                            "name": name,
                            "label": label,
                            "required": field.get("required").and_then(|r| r.as_bool()).unwrap_or(false),
                            "secret": field.get("is_secret").and_then(|s| s.as_bool()).unwrap_or(false),
                        }))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(fields)
    }

    /// Store a key with Composio as this owner's connection.
    ///
    /// The values go to Composio and nowhere else: they are not returned by the route, not written
    /// to the state directory and not put in a log line. Callers get an account id and a status,
    /// which is all the app needs to draw a connected card.
    async fn connect_with_key(
        &self,
        slug: &str,
        values: &Map<String, Value>,
    ) -> Result<(String, String), String> {
        let config = self.key_auth_config(slug).await?;
        let reply = self
            .call(
                "POST",
                "/connected_accounts",
                Some(json!({
                    "auth_config": {"id": config},
                    "user_id": self.user,
                    "connection": {"state": {"authScheme": "API_KEY", "val": values}},
                })),
            )
            .await?;
        let id = reply
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .ok_or_else(|| format!("Composio did not create a connection for {slug}"))?;
        let status = reply.get("status").and_then(|s| s.as_str()).unwrap_or("").to_string();
        Ok((id, status))
    }
}

/// What one upstream `/tools` walk came back with: the rows collected, the upstream cursor for
/// anything beyond them (if any), and Composio's own total when it gave one.
struct ToolBatch {
    items: Vec<Value>,
    next: Option<String>,
    total: Option<u64>,
}

fn items_of(reply: &Value) -> Vec<Value> {
    match reply {
        Value::Object(map) => map
            .get("items")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default(),
        Value::Array(rows) => rows.clone(),
        _ => Vec::new(),
    }
}

/// The message Composio sent, or the plain status sentence when it sent no structured error.
///
/// Only the structured `error.message` / `message` / `detail` is read; echoing the whole body would
/// repeat whatever the request contained, and a refusal is not a place to leak an argument back.
fn upstream_message(text: &str, status: StatusCode) -> String {
    if let Ok(body) = serde_json::from_str::<Value>(text) {
        for pointer in ["/error/message", "/message", "/detail"] {
            if let Some(message) = body.pointer(pointer).and_then(Value::as_str) {
                if !message.trim().is_empty() {
                    return message.trim().to_string();
                }
            }
        }
    }
    format!("Composio refused the request ({})", status.as_u16())
}

fn toolkit_of(row: &Value) -> String {
    let nested = row.get("toolkit").and_then(|t| t.get("slug")).and_then(|s| s.as_str());
    let flat = row.get("toolkit_slug").and_then(|s| s.as_str());
    nested.or(flat).unwrap_or("").trim().to_lowercase()
}

/// The toolkit a Composio tool slug belongs to: slugs are `{TOOLKIT}_{ACTION}` and the catalogue
/// slugs are the lower-case prefix (`GMAIL_SEND_EMAIL` → `gmail`). `None` when the prefix is not a
/// toolkit this host offers, which is the only case where an account cannot be narrowed.
fn toolkit_for_tool(tool: &str) -> Option<&'static str> {
    let prefix = tool.split('_').next().unwrap_or("").to_ascii_lowercase();
    CATALOG.iter().map(|(slug, _, _)| *slug).find(|slug| *slug == prefix)
}

/// A label that does not move when the account list is reordered.
///
/// `account 1`, `account 2` were positional: adding a second Gmail renamed the first, so an account
/// a bot had just been told to use answered under a different name a moment later. The alias/email
/// is the owner's word for it; failing that, the id's tail is stable for as long as the account is.
fn account_label(row: &Value) -> String {
    for key in ["alias", "alias_name", "email", "account_email"] {
        if let Some(value) = row.get(key).and_then(|v| v.as_str()) {
            if !value.trim().is_empty() {
                return value.trim().to_string();
            }
        }
    }
    match account_id(row) {
        Some(id) => {
            let tail: String = id.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            if tail.is_empty() {
                "account".to_string()
            } else {
                format!("account {tail}")
            }
        }
        None => "account".to_string(),
    }
}

/// An account id written so it can be recognised but not reused by accident from a log line.
fn mask_account(id: &str) -> String {
    let chars: Vec<char> = id.trim().chars().collect();
    match chars.len() {
        0 => "…".to_string(),
        1..=8 => format!("{}…", chars[..3.min(chars.len())].iter().collect::<String>()),
        n => format!(
            "{}…{}",
            chars[..4].iter().collect::<String>(),
            chars[n - 4..].iter().collect::<String>()
        ),
    }
}

fn account_candidates(rows: &[Value]) -> String {
    rows.iter()
        .filter_map(|row| account_id(row).map(|id| format!("{id} ({})", account_label(row))))
        .collect::<Vec<_>>()
        .join(", ")
}

fn account_id(row: &Value) -> Option<String> {
    row.get("id").or_else(|| row.get("nanoid")).and_then(|v| v.as_str()).map(str::to_string)
}

fn valid_slug(slug: &str) -> bool {
    CATALOG.iter().any(|(s, _, _)| *s == slug)
}

pub async fn list(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let api = composio(&st);
    Ok(Json(services(api.accounts(None).await, api.configured(), &api.user)))
}

/// The Integrations screen's payload, from one account read — or from the reason there was none.
///
/// `available` means "this host could ask", so a Composio that is unreachable or refusing the key
/// renders as unavailable with the cause in `error`, not as nine services the owner has simply not
/// connected. Everything else about the shape is unchanged, because the apps already decode it.
fn services(rows: Result<Vec<Value>, String>, configured: bool, user: &str) -> Value {
    let (all, error) = match rows {
        Ok(rows) => (rows, None),
        Err(reason) => (Vec::new(), Some(reason)),
    };
    let available = configured && error.is_none();
    let mut services = Vec::new();
    for (slug, name, blurb) in CATALOG {
        let rows: Vec<&Value> = all.iter().filter(|r| toolkit_of(r) == slug).collect();
        let accounts: Vec<Value> = rows
            .iter()
            .map(|row| json!({"id": account_id(row), "label": account_label(row)}))
            .collect();
        services.push(json!({
            "slug": slug,
            "name": name,
            "blurb": blurb,
            "connected": !accounts.is_empty(),
            "account_id": rows.first().and_then(|r| account_id(r)),
            "available": available,
            // The app draws the key form only for services it is told are key-based; without this
            // flag every row looked OAuth-only and Cloudflare/Vercel opened the browser flow.
            "key_based": key_based(slug),
            "accounts": accounts,
        }));
    }
    let mut body = json!({
        "configured": configured,
        "user": user,
        "services": services,
    });
    if let Some(error) = error {
        body["error"] = json!(error);
    }
    body
}

#[derive(Deserialize)]
pub struct ConnectBody {
    #[serde(default)]
    pub alias: Option<String>,
}

pub async fn connect(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    body: Option<Json<ConnectBody>>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_slug(&slug) {
        return Err(bad(StatusCode::NOT_FOUND, "unknown integration"));
    }
    let alias = body
        .and_then(|Json(b)| b.alias)
        .map(|a| a.trim().chars().take(40).collect::<String>())
        .filter(|a| !a.is_empty());
    match composio(&st).connect_link(&slug, alias.as_deref()).await {
        Ok(url) => Ok(Json(json!({"url": url}))),
        Err(e) => Err(bad(StatusCode::CONFLICT, e)),
    }
}

/// Query for the tool listing. Every value is a string so this module owns the parse and can say
/// what was wrong with it; axum's own integer rejection is a bare 400 with no explanation.
#[derive(Deserialize, Default)]
pub struct ToolsQuery {
    #[serde(default)]
    pub limit: Option<String>,
    /// Opaque to the caller: pass `next_cursor` back verbatim.
    #[serde(default)]
    pub cursor: Option<String>,
    #[serde(default)]
    pub offset: Option<String>,
}

/// `(offset, limit)` for one listing, or the refusal that says which input was wrong.
fn tools_window(query: &ToolsQuery) -> Result<(usize, usize), Fail> {
    let limit = match query.limit.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        None => TOOLS_DEFAULT_LIMIT,
        Some(raw) => raw.parse::<usize>().map_err(|_| {
            bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                format!("limit must be a whole number between 1 and {TOOLS_MAX_LIMIT}"),
            )
        })?,
    };
    if limit == 0 || limit > TOOLS_MAX_LIMIT {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("limit must be between 1 and {TOOLS_MAX_LIMIT}"),
        ));
    }
    let explicit = query.offset.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let offset = match (query.cursor.as_deref().map(str::trim).filter(|v| !v.is_empty()), explicit) {
        (Some(_), Some(_)) => {
            return Err(bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "pass cursor or offset, not both",
            ))
        }
        (Some(cursor), None) => cursor.parse::<usize>().map_err(|_| {
            bad(
                StatusCode::UNPROCESSABLE_ENTITY,
                "cursor is not one this host issued; pass back next_cursor verbatim",
            )
        })?,
        (None, Some(offset)) => offset.parse::<usize>().map_err(|_| {
            bad(StatusCode::UNPROCESSABLE_ENTITY, "offset must be a whole number")
        })?,
        (None, None) => 0,
    };
    if offset > TOOLS_MAX_OFFSET {
        return Err(bad(
            StatusCode::UNPROCESSABLE_ENTITY,
            format!("offset must not exceed {TOOLS_MAX_OFFSET}"),
        ));
    }
    Ok((offset, limit))
}

/// One row of the listing.
///
/// `description` and `input_parameters` are copied from the task level of Composio's
/// `GET /api/v3.1/tools` items (`description` and `input_parameters` respectively). That schema is
/// the tool's own JSON schema — `type`, `properties` and `required`, with each property's `type` —
/// so a caller reads `owner`/`repo`/`per_page` instead of guessing them before a write. Nothing here
/// is synthesised: a tool with no schema gets no `input_parameters` field rather than an invented
/// empty one.
fn tool_record(tool: &Value) -> Option<Value> {
    let slug = tool.get("slug").and_then(Value::as_str)?.trim();
    if slug.is_empty() {
        return None;
    }
    let mut record = json!({
        "slug": slug,
        "name": tool.get("name").and_then(Value::as_str).unwrap_or(""),
        "description": tool.get("description").and_then(Value::as_str).unwrap_or(""),
    });
    if let Some(schema) = tool.get("input_parameters") {
        if schema.is_object() {
            record["input_parameters"] = schema.clone();
        }
    }
    Some(record)
}

/// Slice one window out of the rows fetched so far and say truthfully whether that is all.
///
/// `complete` is the answer the old route could not give: it returned 50 alphabetical rows with no
/// cursor, so a bot could not tell "this toolkit has 50 tools" from "this host stopped at 50". Here
/// `complete` is true only when Composio's total says the window reaches the end (or, with no total,
/// when there is no next upstream cursor and nothing left in hand).
fn tools_page(
    all: &[Value],
    upstream_next: Option<&str>,
    total: Option<u64>,
    offset: usize,
    limit: usize,
) -> Value {
    let tools: Vec<Value> = all
        .iter()
        .skip(offset)
        .take(limit)
        .filter_map(tool_record)
        .collect();
    let returned = tools.len();
    let next_offset = offset.saturating_add(returned);
    let more = match total {
        Some(total) => (next_offset as u64) < total,
        None => upstream_next.is_some() || all.len() > next_offset,
    };
    let mut body = json!({
        "tools": tools,
        "limit": limit,
        "offset": offset,
        "returned": returned,
        "has_more": more,
        "complete": !more,
    });
    if let Some(total) = total {
        body["total"] = json!(total);
    }
    if more {
        body["next_cursor"] = json!(next_offset.to_string());
    }
    body
}

/// The listing, without the device gate: the piece a test can point at a stub upstream.
async fn tool_listing(api: &Composio, slug: &str, query: &ToolsQuery) -> Result<Value, Fail> {
    let (offset, limit) = tools_window(query)?;
    let want = offset.saturating_add(limit);
    let batch = api
        .tools_up_to(slug, want)
        .await
        .map_err(|e| bad(StatusCode::CONFLICT, e))?;
    let mut body = tools_page(&batch.items, batch.next.as_deref(), batch.total, offset, limit);
    body["toolkit"] = json!(slug);
    Ok(body)
}

pub async fn tools(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Query(query): Query<ToolsQuery>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !valid_slug(&slug) {
        return Err(bad(StatusCode::NOT_FOUND, "unknown integration"));
    }
    tool_listing(&composio(&st), &slug, &query).await.map(Json)
}

#[derive(Deserialize)]
pub struct AliasBody {
    pub alias: String,
    #[serde(default)]
    pub account_id: Option<String>,
}

pub async fn set_alias(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    Json(body): Json<AliasBody>,
) -> Result<StatusCode, Fail> {
    require_device(&st, &headers)?;
    if !valid_slug(&slug) {
        return Err(bad(StatusCode::NOT_FOUND, "unknown integration"));
    }
    let api = composio(&st);
    let id = match body.account_id.filter(|i| !i.trim().is_empty()) {
        Some(id) => id,
        None => {
            // A lookup that failed is not "nothing connected": say which one it was.
            let rows = api
                .accounts(Some(&slug))
                .await
                .map_err(|e| bad(StatusCode::CONFLICT, e))?;
            rows.first()
                .and_then(account_id)
                .ok_or_else(|| bad(StatusCode::CONFLICT, "nothing is connected for that service"))?
        }
    };
    let alias = body.alias.trim().chars().take(40).collect::<String>();
    if alias.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "an alias is required"));
    }
    let path = format!("/connected_accounts/{}", urlencoding::encode(&id));
    api.call("PATCH", &path, Some(json!({"alias": alias})))
        .await
        .map_err(|e| bad(StatusCode::CONFLICT, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct DisconnectBody {
    #[serde(default)]
    pub account_id: Option<String>,
}

pub async fn disconnect(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    body: Option<Json<DisconnectBody>>,
) -> Result<StatusCode, Fail> {
    require_device(&st, &headers)?;
    if !valid_slug(&slug) {
        return Err(bad(StatusCode::NOT_FOUND, "unknown integration"));
    }
    let api = composio(&st);
    let requested = body.and_then(|Json(b)| b.account_id).filter(|i| !i.trim().is_empty());
    let id = match requested {
        Some(id) => id,
        None => {
            let rows = api
                .accounts(Some(&slug))
                .await
                .map_err(|e| bad(StatusCode::CONFLICT, e))?;
            rows.first()
                .and_then(account_id)
                .ok_or_else(|| bad(StatusCode::CONFLICT, "nothing is connected for that service"))?
        }
    };
    let path = format!("/connected_accounts/{}", urlencoding::encode(&id));
    api.call("DELETE", &path, None)
        .await
        .map_err(|e| bad(StatusCode::CONFLICT, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, Default)]
pub struct RunBody {
    /// Canonical name. `tool` is accepted too: the first shipped script sent it and every
    /// documented call answered `missing field tool_slug` with a 422, which read as a broken route.
    #[serde(default, alias = "tool")]
    pub tool_slug: String,
    #[serde(default)]
    pub arguments: Option<Map<String, Value>>,
    #[serde(default)]
    pub account_id: Option<String>,
}

/// The account a run should use, or the refusal that names the input to change.
///
/// Without an account id this used to leave the choice to Composio's session, which silently picks
/// one — with two Gmails, the wrong mailbox half the time. A single active account is now stated
/// explicitly; more than one is refused with the candidates in the sentence. An id or a label is
/// accepted, because the listing prints both and a bot should not have to translate.
async fn choose_account(
    api: &Composio,
    tool: &str,
    requested: Option<&str>,
) -> Result<Option<String>, Fail> {
    let toolkit = toolkit_for_tool(tool);
    let rows = match api.accounts(toolkit).await {
        Ok(rows) => rows,
        // A read that failed is not evidence the account is wrong: let the execute call speak
        // rather than refusing a run because the listing was briefly unavailable.
        Err(_) => return Ok(requested.map(str::to_string)),
    };
    if let Some(requested) = requested.map(str::trim).filter(|v| !v.is_empty()) {
        if let Some(id) = rows.iter().find_map(|row| {
            account_id(row).filter(|id| id.eq_ignore_ascii_case(requested))
        }) {
            return Ok(Some(id));
        }
        let by_label: Vec<&Value> = rows
            .iter()
            .filter(|row| account_label(row).eq_ignore_ascii_case(requested))
            .collect();
        return match by_label.len() {
            1 => Ok(account_id(by_label[0])),
            0 => Err(bad(
                StatusCode::CONFLICT,
                format!(
                    "account `{}` is not connected for {tool}; pass account_id as one of: {}",
                    mask_account(requested),
                    account_candidates(&rows)
                ),
            )),
            _ => Err(bad(
                StatusCode::CONFLICT,
                format!(
                    "`{requested}` matches more than one connected account for {tool}; pass account_id as one of: {}",
                    account_candidates(&rows)
                ),
            )),
        };
    }
    match rows.len() {
        0 => Ok(None),
        1 => Ok(account_id(&rows[0])),
        _ => Err(bad(
            StatusCode::CONFLICT,
            format!(
                "{tool} can use more than one connected account; pass account_id as one of: {}",
                account_candidates(&rows)
            ),
        )),
    }
}

/// A tool result that says `successful: false` with HTTP 200 is a failure, and the old route passed
/// it through as one. The sentence names the tool and the upstream status so a bot reports "GitHub
/// said 404" rather than "the call worked and returned nothing".
fn failed_tool_sentence(tool: &str, reply: &Value) -> String {
    let data = reply.get("data");
    let status = data
        .and_then(|d| d.get("status_code"))
        .and_then(Value::as_u64);
    let http_error = data
        .and_then(|d| d.get("http_error"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty());
    match (status, http_error) {
        (Some(status), Some(error)) => format!("{tool} failed upstream (HTTP {status}): {error}"),
        (Some(status), None) => format!("{tool} failed upstream (HTTP {status})"),
        (None, Some(error)) => format!("{tool} failed upstream: {error}"),
        (None, None) => match reply.get("error").and_then(Value::as_str) {
            Some(error) if !error.trim().is_empty() => format!("{tool} failed: {}", error.trim()),
            _ => format!("{tool} failed and Composio did not say why"),
        },
    }
}

/// The sentence for a tool slug Composio does not know, with the listing call that would have
/// answered the question. It deliberately differs from the account sentence: both used to arrive
/// as `Composio refused the request (404)`, which named neither mistake.
fn unknown_tool_sentence(tool: &str) -> String {
    match toolkit_for_tool(tool) {
        Some(slug) => format!(
            "no tool named `{tool}` was found; list this toolkit's tools with GET /v1/integrations/{slug}/tools"
        ),
        None => format!(
            "no tool named `{tool}` was found; list a toolkit's tools with GET /v1/integrations/{{slug}}/tools"
        ),
    }
}

/// `run`, without the device gate: a stub upstream can exercise every branch.
async fn run_tool(api: &Composio, body: RunBody) -> Result<Json<Value>, Fail> {
    let tool = body.tool_slug.trim().to_string();
    if tool.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "a tool is required"));
    }
    let requested = body
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty());
    let account = choose_account(api, &tool, requested).await?;
    let path = format!("/tools/execute/{}", urlencoding::encode(&tool));
    let mut payload = json!({
        "user_id": api.user,
        "arguments": body.arguments.unwrap_or_default(),
    });
    if let Some(account) = account {
        payload["connected_account_id"] = json!(account);
    }
    match api.call_detailed("POST", &path, Some(payload)).await {
        Ok(reply) => {
            if reply.get("successful").and_then(Value::as_bool) == Some(false) {
                return Err(bad(StatusCode::BAD_GATEWAY, failed_tool_sentence(&tool, &reply)));
            }
            Ok(Json(reply))
        }
        Err(upstream) => {
            // A 404 may be a slug that does not exist or a genuine refusal. Ask whether the tool
            // exists before blaming the caller; anything else keeps the upstream status and message.
            if upstream.status == 404 && matches!(api.tool_exists(&tool).await, Ok(false)) {
                return Err(bad(StatusCode::CONFLICT, unknown_tool_sentence(&tool)));
            }
            Err(bad(
                StatusCode::from_u16(upstream.status).unwrap_or(StatusCode::BAD_GATEWAY),
                upstream.message,
            ))
        }
    }
}

pub async fn run(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(body): Json<RunBody>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    run_tool(&composio(&st), body).await
}

// ---------------------------------------------------------------------------------------------
// Key-based integrations: the services whose connection is a pasted key, not a redirect.
// ---------------------------------------------------------------------------------------------

/// Composio calls these API_KEY schemes: the owner pastes a key (and whatever secondary field the
/// toolkit wants) and there is no browser step at all. Cloudflare and Vercel are the two the bridge
/// offers this way — a toolkit whose only scheme is OAuth is not in this list, and asking for its
/// fields is a 400 rather than an empty list that would draw an empty form.
const KEY_TOOLKITS: [&str; 2] = ["cloudflare", "vercel"];

fn key_based(slug: &str) -> bool {
    KEY_TOOLKITS.contains(&slug)
}

/// `GET /v1/integrations/{slug}/key-fields` — the inputs this service needs, straight from
/// Composio's auth config. Never guessed here: a hard-coded field list rots the first time a
/// toolkit adds one.
pub async fn key_fields(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !key_based(&slug) {
        return Err(bad(StatusCode::BAD_REQUEST, format!("{slug} is not connected with a key")));
    }
    match composio(&st).key_fields(&slug).await {
        Ok(fields) => Ok(Json(json!({"slug": slug, "fields": fields}))),
        // Composio refused, is unreachable, or this host has no project key: the app cannot draw the
        // form for a reason that is not the app's fault, and 503 says exactly that.
        Err(e) => Err(bad(StatusCode::SERVICE_UNAVAILABLE, e)),
    }
}

#[derive(Deserialize)]
pub struct KeyConnectBody {
    /// The pasted values, keyed by field name. Never echoed, logged or stored on this host.
    #[serde(default)]
    pub values: Option<Map<String, Value>>,
}

/// `POST /v1/integrations/{slug}/key-connect` — store the owner's key as their connection.
///
/// The values arrive over the device's own authenticated link, go straight to Composio, and are not
/// echoed back, logged or persisted — the same rule as a login card. Only an account id and a status
/// come out.
pub async fn key_connect(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(slug): Path<String>,
    body: Option<Json<KeyConnectBody>>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    if !key_based(&slug) {
        return Err(bad(StatusCode::BAD_REQUEST, format!("{slug} is not connected with a key")));
    }

    let mut values: Map<String, Value> = Map::new();
    for (key, value) in body.and_then(|Json(body)| body.values).unwrap_or_default() {
        let text = match value {
            Value::String(text) => text,
            Value::Null => String::new(),
            other => other.to_string(),
        };
        // A field the owner left blank is not a field: sending "" to Composio stores an empty
        // credential and the connected card would lie.
        if text.trim().is_empty() {
            continue;
        }
        values.insert(key, json!(text));
    }
    if values.is_empty() {
        return Err(bad(StatusCode::UNPROCESSABLE_ENTITY, "values are required"));
    }

    // No values in this line, ever — the slug and the outcome are the whole diagnosis.
    match composio(&st).connect_with_key(&slug, &values).await {
        Ok((account_id, status)) => {
            eprintln!("integrations: key-connect {slug} -> connected");
            Ok(Json(json!({"ok": true, "account_id": account_id, "status": status})))
        }
        Err(e) => {
            eprintln!("integrations: key-connect {slug} -> refused");
            Err(bad(StatusCode::BAD_GATEWAY, e))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// The two integration keys: Composio and Tailscale
// ---------------------------------------------------------------------------------------------
//
// ```text
// GET    /v1/integrations/composio    → {name,label,purpose,configured,mask,source,path}
// POST   /v1/integrations/composio    {key} → the same shape, after the write
// DELETE /v1/integrations/composio    → {…, removed:bool}
// GET|POST|DELETE /v1/integrations/tailscale   — identical
// ```
//
// The value arrives in a body, is written `0600` under `<state>/integrations/<name>.key`, and is
// answered only as a mask plus the name of the source in force (`stored`, `environment`,
// `env-file`, `legacy-file`, `none`). No answer, log line or audit record carries the key: the
// audit fields are the integration's *name* and the outcome. Behind `require_device`, like the
// provider login routes.

#[derive(Deserialize)]
pub struct IntegrationKeyBody {
    #[serde(default)]
    pub key: String,
}

fn key_fail(error: crate::integration_keys::KeyError) -> Fail {
    (
        StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR),
        Json(json!({"detail": error.message, "code": error.code})),
    )
}

fn key_json(status: &crate::integration_keys::Status) -> Value {
    let entry = crate::integration_keys::find(status.id);
    json!({
        "name": status.id,
        "label": entry.map(|e| e.label).unwrap_or(status.id),
        "purpose": entry.map(|e| e.purpose).unwrap_or(""),
        "configured": status.configured,
        "mask": status.mask,
        "source": status.source,
        "path": status.path,
    })
}

fn key_audit(st: &AppState, caller: &str, event: &str, name: &str, outcome: &str, reason: &str) {
    use crate::audit::Event;
    if crate::integration_keys::find(name).is_none() {
        return;
    }
    st.audit.emit(
        event,
        Event {
            device: Some(caller),
            method: Some(name),
            outcome: Some(outcome),
            reason: Some(reason),
            ..Default::default()
        },
    );
}

async fn key_status(st: &AppState, headers: &HeaderMap, name: &str) -> Result<Json<Value>, Fail> {
    require_device(st, headers)?;
    let status = crate::integration_keys::status(st, name)
        .ok_or_else(|| bad(StatusCode::NOT_FOUND, "this host has no such integration"))?;
    Ok(Json(key_json(&status)))
}

async fn key_store(
    st: &AppState,
    headers: &HeaderMap,
    name: &str,
    body: &[u8],
) -> Result<Json<Value>, Fail> {
    let caller = require_device(st, headers)?;
    // A fixed sentence rather than the parser's: a body that is not JSON may carry a key in the part
    // serde quotes, and this route never repeats what it was sent.
    let parsed: IntegrationKeyBody = serde_json::from_slice(body).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "detail": "body must be a JSON object with `key`",
                "code": "invalid_body",
            })),
        )
    })?;
    match crate::integration_keys::set(st, name, &parsed.key) {
        Ok(status) => {
            key_audit(st, &caller, "integrations.key_set", name, "stored", status.source);
            Ok(Json(key_json(&status)))
        }
        Err(error) => {
            key_audit(st, &caller, "integrations.key_set", name, "refused", error.code);
            Err(key_fail(error))
        }
    }
}

async fn key_remove(st: &AppState, headers: &HeaderMap, name: &str) -> Result<Json<Value>, Fail> {
    let caller = require_device(st, headers)?;
    match crate::integration_keys::remove(st, name) {
        Ok(removed) => {
            key_audit(st, &caller, "integrations.key_removed", name,
                      if removed { "removed" } else { "missing" }, "all");
            let status = crate::integration_keys::status(st, name);
            let mut body = status.as_ref().map(key_json).unwrap_or_else(|| json!({"name": name}));
            body["removed"] = json!(removed);
            Ok(Json(body))
        }
        Err(error) => {
            key_audit(st, &caller, "integrations.key_removed", name, "refused", error.code);
            Err(key_fail(error))
        }
    }
}

pub async fn composio_key_get(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    key_status(&st, &headers, crate::integration_keys::COMPOSIO).await
}

pub async fn composio_key_set(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    key_store(&st, &headers, crate::integration_keys::COMPOSIO, &body).await
}

pub async fn composio_key_delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    key_remove(&st, &headers, crate::integration_keys::COMPOSIO).await
}

pub async fn tailscale_key_get(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    key_status(&st, &headers, crate::integration_keys::TAILSCALE).await
}

pub async fn tailscale_key_set(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    key_store(&st, &headers, crate::integration_keys::TAILSCALE, &body).await
}

pub async fn tailscale_key_delete(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    key_remove(&st, &headers, crate::integration_keys::TAILSCALE).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn service<'a>(body: &'a Value, slug: &str) -> &'a Value {
        body["services"]
            .as_array()
            .expect("services")
            .iter()
            .find(|s| s["slug"] == slug)
            .unwrap_or_else(|| panic!("{slug} is missing from the catalog"))
    }

    /// The bug this closes: a Composio that could not be reached answered with an empty account
    /// list, so the screen said "nothing connected" and the phone's error said "could not reach the
    /// host" — two descriptions of a fault neither of them named.
    #[test]
    fn an_unreachable_composio_is_named_not_rendered_as_nothing_connected() {
        let body = services(
            Err("Composio unreachable: connection refused".to_string()),
            true,
            "dune-owner",
        );
        assert_eq!(body["error"], "Composio unreachable: connection refused");
        assert_eq!(body["configured"], true, "the key is still on this host");
        for row in body["services"].as_array().expect("services") {
            assert_eq!(row["available"], false, "{} still claims Composio answered", row["slug"]);
            assert_eq!(row["connected"], false);
        }
        assert_eq!(
            body["services"].as_array().expect("services").len(),
            CATALOG.len(),
            "every row is still drawn, so the screen keeps its shape"
        );
    }

    #[test]
    fn a_working_read_marks_every_service_available() {
        let body = services(Ok(Vec::new()), true, "dune-owner");
        assert!(body.get("error").is_none(), "a successful read has nothing to report");
        for row in body["services"].as_array().expect("services") {
            assert_eq!(row["available"], true);
            assert_eq!(row["connected"], false, "nobody has connected anything yet");
        }
    }

    #[test]
    fn an_active_account_connects_only_its_own_service() {
        let rows = vec![json!({
            "id": "acc-1",
            "status": "ACTIVE",
            "alias": "work",
            "toolkit": {"slug": "gmail"},
        })];
        let body = services(Ok(rows), true, "dune-owner");
        assert_eq!(service(&body, "gmail")["connected"], true);
        assert_eq!(service(&body, "gmail")["account_id"], "acc-1");
        assert_eq!(service(&body, "gmail")["accounts"][0]["label"], "work");
        assert_eq!(
            service(&body, "googlecalendar")["connected"],
            false,
            "one Gmail must not light up the calendar"
        );
    }

    #[test]
    fn a_keyless_host_says_so_once() {
        let body = services(Err("no Composio key on this host".to_string()), false, "dune-owner");
        assert_eq!(body["configured"], false);
        assert_eq!(body["error"], "no Composio key on this host");
        assert_eq!(service(&body, "gmail")["available"], false);
    }

    /// GitHub is one of the toolkit rows, not a field of its own: the Integrations panel draws the
    /// same Connect/Disconnect card the Google toolkits get, and nothing in the answer is a token.
    #[test]
    fn github_is_offered_from_the_toolkit_table_and_never_renders_a_token() {
        let rows = vec![json!({
            "id": "acc-gh",
            "status": "ACTIVE",
            "alias": "work",
            "toolkit": {"slug": "github"},
        })];
        let body = services(Ok(rows), true, "dune-owner");
        let github = service(&body, "github");
        assert_eq!(github["name"], "GitHub");
        assert_eq!(github["blurb"], "Repos, issues and pull requests");
        assert_eq!(github["connected"], true);
        assert_eq!(github["account_id"], "acc-gh");
        assert_eq!(github["accounts"][0]["label"], "work");
        // OAuth through Composio, not the typed-key form Cloudflare and Vercel use.
        assert_eq!(github["key_based"], false);

        // The payload carries the account's label and id, never a credential. A key or token that
        // reached this document would be the leak the card exists to avoid.
        let rendered = body.to_string();
        for forbidden in ["token", "access_token", "client_secret", "api_key", "DUNE_COMPOSIO"] {
            assert!(
                !rendered.contains(forbidden),
                "the integrations answer must never carry `{forbidden}`: {rendered}"
            );
        }
    }

    // ---------------------------------------------------------------------------------------
    // The seven integration faults, through a loopback stand-in for Composio.
    // ---------------------------------------------------------------------------------------

    fn api_at(base: &str) -> Composio {
        Composio {
            key: "test-key".into(),
            user: DEFAULT_USER.into(),
            client: client().clone(),
            base: base.to_string(),
        }
    }

    /// A stand-in Composio: the three endpoints these routes use, answering from one plan.
    #[derive(Clone, Default)]
    struct Stub {
        accounts: Vec<Value>,
        tools: Vec<Value>,
        execute_status: u16,
        execute: Value,
    }

    async fn stub_accounts(
        State(stub): State<Arc<Stub>>,
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Json<Value> {
        let mut rows = stub.accounts.clone();
        if let Some(slug) = query.get("toolkit_slug") {
            rows.retain(|row| toolkit_of(row) == *slug);
        }
        Json(json!({"items": rows}))
    }

    async fn stub_tools(
        State(stub): State<Arc<Stub>>,
        Query(query): Query<std::collections::HashMap<String, String>>,
    ) -> Json<Value> {
        let mut rows = stub.tools.clone();
        if let Some(wanted) = query.get("tool_slugs") {
            rows.retain(|row| {
                wanted
                    .split(',')
                    .any(|slug| row.get("slug").and_then(Value::as_str) == Some(slug))
            });
        }
        let limit = query
            .get("limit")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(rows.len().max(1));
        let total = rows.len() as u64;
        let page: Vec<Value> = rows.into_iter().take(limit).collect();
        let more = (page.len() as u64) < total;
        Json(json!({
            "items": page,
            "total_items": total,
            "total_pages": 1,
            "current_page": 1,
            "next_cursor": if more { json!("upstream-next") } else { Value::Null },
        }))
    }

    async fn stub_execute(State(stub): State<Arc<Stub>>) -> (StatusCode, Json<Value>) {
        let status = StatusCode::from_u16(stub.execute_status).unwrap_or(StatusCode::OK);
        (status, Json(stub.execute.clone()))
    }

    async fn stub_server(stub: Stub) -> String {
        let app = axum::Router::new()
            .route("/connected_accounts", axum::routing::get(stub_accounts))
            .route("/tools", axum::routing::get(stub_tools))
            .route("/tools/execute/{slug}", axum::routing::post(stub_execute))
            .with_state(Arc::new(stub));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
        let addr = listener.local_addr().expect("addr");
        tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        format!("http://{addr}")
    }

    fn gmail_account(id: &str, label: &str) -> Value {
        json!({"id": id, "status": "ACTIVE", "alias": label, "toolkit": {"slug": "gmail"}})
    }

    fn generated_tools(count: usize) -> Vec<Value> {
        (0..count)
            .map(|i| json!({"slug": format!("GITHUB_TOOL_{i:03}"), "name": format!("Tool {i}")}))
            .collect()
    }

    /// Fault 1: the shipped script sent `tool`; the route demanded `tool_slug` and 422'd every
    /// documented call. Both spellings are the same request now, and the canonical name stays.
    #[test]
    fn the_run_body_accepts_the_canonical_name_and_the_tool_alias() {
        let canonical: RunBody =
            serde_json::from_value(json!({"tool_slug": "GMAIL_SEND_EMAIL"})).expect("canonical");
        let alias: RunBody =
            serde_json::from_value(json!({"tool": "GMAIL_SEND_EMAIL"})).expect("alias");
        assert_eq!(canonical.tool_slug, "GMAIL_SEND_EMAIL");
        assert_eq!(alias.tool_slug, "GMAIL_SEND_EMAIL");
        // A body with neither is still a 422 from the handler, not a serde error naming a field.
        let empty: RunBody = serde_json::from_value(json!({})).expect("empty body");
        assert!(empty.tool_slug.is_empty());
    }

    /// Faults 2 and 3: a tool that failed came back 200 with `successful: false` and a null
    /// `data`, which the script printed as success. It is a 502 whose sentence names the tool and
    /// the status the upstream gave.
    #[tokio::test]
    async fn a_failed_tool_answers_502_naming_it_and_the_upstream_status() {
        let base = stub_server(Stub {
            accounts: vec![gmail_account("acc-1", "work")],
            execute_status: 200,
            execute: json!({
                "successful": false,
                "data": {"http_error": "Not Found", "status_code": 404},
                "error": null,
                "log_id": "log-1"
            }),
            ..Default::default()
        })
        .await;
        let err = run_tool(
            &api_at(&base),
            RunBody { tool_slug: "GMAIL_SEND_EMAIL".into(), ..Default::default() },
        )
        .await
        .expect_err("a failed tool must not answer 200");
        assert_eq!(err.0, StatusCode::BAD_GATEWAY);
        let detail = err.1 .0["detail"].as_str().expect("detail");
        assert!(detail.contains("GMAIL_SEND_EMAIL"), "{detail}");
        assert!(detail.contains("404"), "{detail}");
    }

    #[tokio::test]
    async fn a_successful_tool_stays_200_and_keeps_its_data() {
        let base = stub_server(Stub {
            accounts: vec![gmail_account("acc-1", "work")],
            execute_status: 200,
            execute: json!({"successful": true, "data": {"messages": [1, 2]}, "error": null}),
            ..Default::default()
        })
        .await;
        let body = run_tool(
            &api_at(&base),
            RunBody { tool_slug: "GMAIL_FETCH_EMAILS".into(), ..Default::default() },
        )
        .await
        .expect("success");
        assert_eq!(body.0["successful"], true);
        assert_eq!(body.0["data"]["messages"], json!([1, 2]));
    }

    /// Fault 4: the listing stopped at 50 alphabetical rows with no cursor or total, so a working
    /// GitHub tool past the fiftieth was invisible. A window past 50 is returned and the answer
    /// says whether it is all of it.
    #[tokio::test]
    async fn the_listing_pages_past_fifty_and_reports_true_completeness() {
        let base = stub_server(Stub { tools: generated_tools(130), ..Default::default() }).await;
        let api = api_at(&base);

        let first = tool_listing(
            &api,
            "github",
            &ToolsQuery { limit: Some("100".into()), ..Default::default() },
        )
        .await
        .expect("first page");
        assert_eq!(first["tools"].as_array().expect("tools").len(), 100);
        assert_eq!(first["returned"], 100);
        assert_eq!(first["total"], 130);
        assert_eq!(first["complete"], false);
        assert_eq!(first["has_more"], true);
        let cursor = first["next_cursor"].as_str().expect("next_cursor").to_string();

        let second = tool_listing(
            &api,
            "github",
            &ToolsQuery { cursor: Some(cursor), ..Default::default() },
        )
        .await
        .expect("second page");
        assert_eq!(second["tools"].as_array().expect("tools").len(), 30);
        assert_eq!(second["complete"], true);
        assert_eq!(second["has_more"], false);
        assert!(second.get("next_cursor").is_none(), "the last page has no cursor");

        // The default is 50 — still a window, and it says so rather than reading as the catalogue.
        let default = tool_listing(&api, "github", &ToolsQuery::default())
            .await
            .expect("default page");
        assert_eq!(default["tools"].as_array().expect("tools").len(), 50);
        assert_eq!(default["complete"], false);

        // A ceiling that is refused, not silently clamped to a smaller page.
        let over = tool_listing(
            &api,
            "github",
            &ToolsQuery { limit: Some("500".into()), ..Default::default() },
        )
        .await
        .expect_err("limit above the ceiling");
        assert_eq!(over.0, StatusCode::UNPROCESSABLE_ENTITY);
        assert!(over.1 .0["detail"].as_str().unwrap().contains("200"));
    }

    /// Fault 5: a record was only `{slug, name}`, so `owner`/`repo`/`per_page` had to be guessed.
    /// The description and Composio's input schema come through unchanged.
    #[tokio::test]
    async fn a_listing_carries_the_tool_input_schema() {
        let tool = json!({
            "slug": "GITHUB_CREATE_ISSUE",
            "name": "Create issue",
            "description": "Create an issue in a repository",
            "input_parameters": {
                "type": "object",
                "properties": {
                    "owner": {"type": "string"},
                    "repo": {"type": "string"},
                    "per_page": {"type": "integer"}
                },
                "required": ["owner", "repo"]
            }
        });
        let base = stub_server(Stub { tools: vec![tool], ..Default::default() }).await;
        let body = tool_listing(&api_at(&base), "github", &ToolsQuery::default())
            .await
            .expect("listing");
        let row = &body["tools"][0];
        assert_eq!(row["description"], "Create an issue in a repository");
        assert_eq!(row["input_parameters"]["required"], json!(["owner", "repo"]));
        assert_eq!(row["input_parameters"]["properties"]["owner"]["type"], "string");
        assert_eq!(row["input_parameters"]["properties"]["per_page"]["type"], "integer");
    }

    /// Fault 6: a typo in the slug and an unknown account both arrived as
    /// `Composio refused the request (404)`. The two sentences now name the input that was wrong.
    #[tokio::test]
    async fn an_unknown_tool_and_a_bad_account_answer_different_sentences() {
        let base = stub_server(Stub {
            accounts: vec![gmail_account("acc-1", "work")],
            tools: vec![json!({"slug": "GMAIL_SEND_EMAIL"})],
            execute_status: 404,
            execute: json!({"error": {"message": "not found"}}),
        })
        .await;
        let api = api_at(&base);

        let unknown = run_tool(
            &api,
            RunBody { tool_slug: "GMAIL_TYPO".into(), ..Default::default() },
        )
        .await
        .expect_err("unknown slug");
        assert_eq!(unknown.0, StatusCode::CONFLICT);
        let unknown_detail = unknown.1 .0["detail"].as_str().expect("detail").to_string();
        assert!(unknown_detail.contains("GMAIL_TYPO"), "{unknown_detail}");
        assert!(
            unknown_detail.contains("/v1/integrations/gmail/tools"),
            "an unknown slug must point at the listing: {unknown_detail}"
        );

        let bad = run_tool(
            &api,
            RunBody {
                tool_slug: "GMAIL_SEND_EMAIL".into(),
                account_id: Some("acc-bad-9".into()),
                ..Default::default()
            },
        )
        .await
        .expect_err("bad account");
        assert_eq!(bad.0, StatusCode::CONFLICT);
        let bad_detail = bad.1 .0["detail"].as_str().expect("detail").to_string();
        assert!(bad_detail.contains(&mask_account("acc-bad-9")), "{bad_detail}");
        assert!(bad_detail.contains("acc-1 (work)"), "{bad_detail}");
        assert_ne!(unknown_detail, bad_detail, "the two mistakes must not read alike");
    }

    /// The other half of fault 6: a real refusal keeps Composio's status and message rather than
    /// being flattened into 409.
    #[tokio::test]
    async fn a_genuine_refusal_keeps_the_upstream_status_and_message() {
        let base = stub_server(Stub {
            accounts: vec![gmail_account("acc-1", "work")],
            tools: vec![json!({"slug": "GMAIL_SEND_EMAIL"})],
            execute_status: 429,
            execute: json!({"error": {"message": "rate limited"}}),
        })
        .await;
        let err = run_tool(
            &api_at(&base),
            RunBody { tool_slug: "GMAIL_SEND_EMAIL".into(), ..Default::default() },
        )
        .await
        .expect_err("refusal");
        assert_eq!(err.0, StatusCode::TOO_MANY_REQUESTS);
        assert_eq!(err.1 .0["detail"], "rate limited");
    }

    /// Fault 7: `run` without an account silently let Composio pick one. With two Gmails it now
    /// refuses and names both, so the caller can choose.
    #[tokio::test]
    async fn an_ambiguous_run_names_the_accounts_instead_of_picking_one() {
        let base = stub_server(Stub {
            accounts: vec![gmail_account("acc-1", "work"), gmail_account("acc-2", "personal")],
            ..Default::default()
        })
        .await;
        let err = run_tool(
            &api_at(&base),
            RunBody { tool_slug: "GMAIL_SEND_EMAIL".into(), ..Default::default() },
        )
        .await
        .expect_err("two accounts");
        assert_eq!(err.0, StatusCode::CONFLICT);
        let detail = err.1 .0["detail"].as_str().expect("detail");
        assert!(detail.contains("acc-1 (work)"), "{detail}");
        assert!(detail.contains("acc-2 (personal)"), "{detail}");
    }

    /// Fault 7: `accounts[]` now carries its id and a label that follows the account, not its
    /// position in the list.
    #[test]
    fn accounts_carry_ids_and_labels_that_do_not_move_with_order() {
        let rows = vec![
            json!({"id": "acc-aaaa1111", "status": "ACTIVE", "toolkit": {"slug": "gmail"}}),
            json!({"id": "acc-bbbb2222", "status": "ACTIVE", "toolkit": {"slug": "gmail"}}),
        ];
        let body = services(Ok(rows.clone()), true, "dune-owner");
        let accounts = service(&body, "gmail")["accounts"].as_array().expect("accounts");
        assert_eq!(accounts[0]["id"], "acc-aaaa1111");
        assert_eq!(accounts[0]["label"], "account 1111");
        assert_eq!(accounts[1]["id"], "acc-bbbb2222");
        assert_eq!(accounts[1]["label"], "account 2222");

        let mut reversed = rows;
        reversed.reverse();
        let body = services(Ok(reversed), true, "dune-owner");
        let accounts = service(&body, "gmail")["accounts"].as_array().expect("accounts");
        assert_eq!(accounts[0]["id"], "acc-bbbb2222");
        assert_eq!(
            accounts[0]["label"], "account 2222",
            "the label follows the id, not the order the rows arrived in"
        );
    }
}
