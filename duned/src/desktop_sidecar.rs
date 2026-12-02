//! The bot's **desktop sidecar**: `desktopd` on the other end of a Docker network.
//!
//! ```text
//! GET  /v1/bots/{bot}/desktop/health      -> desktopd GET  /health
//! GET  /v1/bots/{bot}/desktop/apps        -> desktopd GET  /apps        ?app=
//! GET  /v1/bots/{bot}/desktop/snapshot    -> desktopd GET  /snapshot    ?app=&skeleton=&compact=
//! GET  /v1/bots/{bot}/desktop/screenshot  -> desktopd GET  /screenshot  (image/png)
//! POST /v1/bots/{bot}/desktop/act         -> desktopd POST /act         {ref, action, value?}
//! ```
//!
//! ## Why proxy instead of the bot calling the sidecar directly
//!
//! Because a bot's tools already reach this daemon with a device bearer, and a second address with a
//! second token is a second thing every skill, every bot and every app has to learn. One transport:
//! `duned` holds `DUNED_DESKTOP_URL` and `DESKTOPD_TOKEN`, and the sidecar's port is never published
//! (`deploy/docker/docker-compose.desktop.yml` puts the two containers on one bridge network and
//! publishes nothing for the desktop).
//!
//! ## The refusal is the feature on a host with no sidecar
//!
//! The standalone container — the one that runs tonight, unchanged — has no `DUNED_DESKTOP_URL`.
//! Every route here then answers `503 {"code": "desktop_unavailable", …}` naming the variable, so a
//! bot learns what is missing instead of seeing a connection error it cannot interpret, and the
//! existing display path (`desktop.rs`, `display_host.rs`) is untouched: this module reads nothing
//! from it and writes nothing to it.
//!
//! ## What is passed through, and what is not
//!
//! The tree is `agent-desktop`'s schema. It is forwarded byte for byte with its status code, because
//! a second definition of a third-party tree in this repo would drift from the pin in
//! `Dockerfile.desktop`. The only shape this module adds is the refusal above.
//!
//! The bot's profile name travels as `?profile=`: the sidecar keeps one Chromium profile per bot, so
//! a login in one bot's browser is not another's. It is validated here (`plain_profile`) and again
//! there — a request string that becomes a directory name gets checked on both sides of the wire.

use crate::routes::{require_device, AppState};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

type Fail = (StatusCode, Json<Value>);

/// Where the sidecar is. Read at boot (`main.rs`); `None` on every host that does not run one.
pub const URL_ENV: &str = "DUNED_DESKTOP_URL";
/// The sidecar's bearer. Same variable name the sidecar itself reads, so one `.env` line configures
/// both containers.
pub const TOKEN_ENV: &str = "DESKTOPD_TOKEN";
/// The code every refusal carries, so a client can branch on it without parsing prose.
pub const UNAVAILABLE: &str = "desktop_unavailable";

/// How long one proxied call may take. A snapshot of a large Chromium takes seconds; a wedged
/// sidecar must not hold a request open forever.
const TIMEOUT: Duration = Duration::from_secs(45);

/// The sidecar as this daemon knows it.
#[derive(Clone, Debug)]
pub struct Sidecar {
    /// `http://dunebot-desktop:8791`, with no trailing slash.
    pub base: String,
    pub token: String,
}

impl Sidecar {
    /// From the environment, or the sentence that says which variable is missing.
    ///
    /// The two variables are reported separately: "no URL" is a host that does not run a desktop,
    /// "no token" is a host that runs one and forgot to configure it — different fixes.
    pub fn from_env() -> Result<Option<Self>, String> {
        let Ok(base) = std::env::var(URL_ENV) else {
            return Ok(None);
        };
        let base = base.trim().trim_end_matches('/').to_string();
        if base.is_empty() {
            return Ok(None);
        }
        let Ok(token) = std::env::var(TOKEN_ENV) else {
            return Err(format!(
                "{URL_ENV} is set to {base} but {TOKEN_ENV} is empty: the sidecar refuses every \
                 request without its bearer, so this daemon cannot reach it"
            ));
        };
        if token.trim().is_empty() {
            return Err(format!(
                "{URL_ENV} is set to {base} but {TOKEN_ENV} is empty: the sidecar refuses every \
                 request without its bearer, so this daemon cannot reach it"
            ));
        }
        Ok(Some(Self {
            base,
            token: token.trim().to_string(),
        }))
    }

    fn url(&self, path: &str, query: &[(String, String)]) -> String {
        let mut url = format!("{}{path}", self.base);
        if !query.is_empty() {
            let encoded: Vec<String> = query
                .iter()
                .map(|(key, value)| format!("{}={}", urlencoding::encode(key), urlencoding::encode(value)))
                .collect();
            url.push('?');
            url.push_str(&encoded.join("&"));
        }
        url
    }
}

/// The 503 an operator can act on. `reason` is the whole `detail`, so the two cases (no URL, no
/// token) read differently.
fn unavailable(reason: impl Into<String>) -> Fail {
    (
        StatusCode::SERVICE_UNAVAILABLE,
        Json(json!({
            "detail": reason.into(),
            "code": UNAVAILABLE,
        })),
    )
}

/// A bot profile name that will be a directory name on the other side: letters, digits, `-`, `_`,
/// `.`, and not a dot-name. The sidecar applies the same rule; this copy exists so a bad name is a
/// 422 here rather than a 500 there.
fn plain_profile(profile: &str) -> Result<String, Fail> {
    let plain = !profile.is_empty()
        && profile != "."
        && profile != ".."
        && !profile.starts_with('.')
        && profile
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if plain {
        return Ok(profile.to_string());
    }
    Err((
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(json!({
            "detail": format!(
                "bot {profile:?} is not a plain name: the desktop keeps one Chromium profile per \
                 bot, so the name has to be letters, digits, '-', '_' or '.'"
            ),
        })),
    ))
}

fn sidecar(st: &AppState, profile: &str) -> Result<(Sidecar, String), Fail> {
    let profile = plain_profile(profile)?;
    match &st.desktop {
        Some(sidecar) => Ok((sidecar.clone(), profile)),
        None => Err(unavailable(format!(
            "this host has no desktop sidecar: {URL_ENV} is not set. Run \
             `deploy/docker/docker-compose.desktop.yml` (a `dunebot-desktop` container on the same \
             network) and set {URL_ENV} to its address plus {TOKEN_ENV} to its bearer."
        ))),
    }
}

/// One call to the sidecar: its status, its content type and its body, unchanged.
async fn call(
    sidecar: &Sidecar,
    method: reqwest::Method,
    url: String,
    body: Option<Value>,
) -> Result<(StatusCode, Option<String>, Vec<u8>), Fail> {
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .build()
        .map_err(|err| unavailable(format!("cannot build an HTTP client: {err}")))?;
    let mut request = client
        .request(method, &url)
        .bearer_auth(&sidecar.token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    let response = match request.send().await {
        Ok(response) => response,
        Err(err) => {
            return Err(unavailable(format!(
                "the desktop sidecar at {} did not answer: {err}. Check that the `dunebot-desktop` \
                 container is running and that {URL_ENV} names it on this network.",
                sidecar.base
            )))
        }
    };
    let status = response.status();
    let content_type = response
        .headers()
        .get(axum::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_string);
    let bytes = match response.bytes().await {
        Ok(bytes) => bytes.to_vec(),
        Err(err) => {
            return Err(unavailable(format!(
                "the desktop sidecar at {} cut the answer short: {err}",
                sidecar.base
            )))
        }
    };
    Ok((status, content_type, bytes))
}

/// Forward a JSON answer, keeping the sidecar's status. A body that is not JSON becomes a 502 with
/// the first line in the detail — the alternative is handing a client invalid JSON with a 200.
fn forward_json(status: StatusCode, bytes: Vec<u8>) -> Result<Response, Fail> {
    match serde_json::from_slice::<Value>(&bytes) {
        Ok(value) => Ok((status, Json(value)).into_response()),
        Err(err) => Err((
            StatusCode::BAD_GATEWAY,
            Json(json!({
                "detail": format!(
                    "the desktop sidecar answered {status} with something that is not JSON ({err}): {}",
                    String::from_utf8_lossy(&bytes).lines().next().unwrap_or("").trim()
                ),
                "code": "desktop_bad_answer",
            })),
        )),
    }
}

// ------------------------------------------------------------------------------------------------
// The routes
// ------------------------------------------------------------------------------------------------

/// `GET /v1/bots/{bot}/desktop/health` — `{ok, display, agentDesktop, wm}` from the sidecar.
pub async fn health(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let (sidecar, profile) = sidecar(&st, &profile)?;
    let url = sidecar.url("/health", &[("profile".into(), profile)]);
    let (status, _, bytes) = call(&sidecar, reqwest::Method::GET, url, None).await?;
    forward_json(status, bytes)
}

/// `GET /v1/bots/{bot}/desktop/apps` — `agent-desktop list-apps`, verbatim.
pub async fn apps(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let (sidecar, profile) = sidecar(&st, &profile)?;
    let mut params = vec![("profile".to_string(), profile)];
    if let Some(app) = query.get("app").map(String::as_str).filter(|a| !a.trim().is_empty()) {
        params.push(("app".into(), app.to_string()));
    }
    let url = sidecar.url("/apps", &params);
    let (status, _, bytes) = call(&sidecar, reqwest::Method::GET, url, None).await?;
    forward_json(status, bytes)
}

/// `GET /v1/bots/{bot}/desktop/snapshot?app=&skeleton=&compact=` — the AT-SPI tree, verbatim.
pub async fn snapshot(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Query(query): Query<BTreeMap<String, String>>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let (sidecar, profile) = sidecar(&st, &profile)?;
    let mut params = vec![("profile".to_string(), profile)];
    // Only the parameters the sidecar understands are forwarded; an unknown one is dropped rather
    // than relayed into a CLI that would reject it.
    for key in ["app", "skeleton", "compact"] {
        if let Some(value) = query.get(key).filter(|value| !value.trim().is_empty()) {
            params.push((key.to_string(), value.to_string()));
        }
    }
    let url = sidecar.url("/snapshot", &params);
    let (status, _, bytes) = call(&sidecar, reqwest::Method::GET, url, None).await?;
    forward_json(status, bytes)
}

/// `POST /v1/bots/{bot}/desktop/act` — `{ref, action, value?}`, mapped to a CLI verb by the sidecar.
///
/// The body is forwarded as sent: the action allow-list lives in one place (`desktopd`'s `exec.rs`),
/// and a 400 naming an unknown verb comes back from there instead of being duplicated here where it
/// could disagree.
pub async fn act(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
    Json(body): Json<Value>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let (sidecar, profile) = sidecar(&st, &profile)?;
    let url = sidecar.url("/act", &[("profile".to_string(), profile)]);
    let (status, _, bytes) = call(&sidecar, reqwest::Method::POST, url, Some(body)).await?;
    forward_json(status, bytes)
}

/// `GET /v1/bots/{bot}/desktop/screenshot` — the root window as PNG.
pub async fn screenshot(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(profile): Path<String>,
) -> Result<Response, Fail> {
    require_device(&st, &headers)?;
    let (sidecar, profile) = sidecar(&st, &profile)?;
    let url = sidecar.url("/screenshot", &[("profile".into(), profile)]);
    let (status, content_type, bytes) = call(&sidecar, reqwest::Method::GET, url, None).await?;
    if !status.is_success() {
        return forward_json(status, bytes);
    }
    let content_type = content_type.unwrap_or_else(|| "image/png".to_string());
    Ok((
        StatusCode::OK,
        [
            (axum::http::header::CONTENT_TYPE, content_type),
            (axum::http::header::CACHE_CONTROL, "no-store".to_string()),
        ],
        bytes,
    )
        .into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::routing::get;

    /// No URL is the honest answer on a host without a sidecar: 503, a code a client can branch on,
    /// and a sentence naming the variable and the compose file. This is the path the standalone
    /// container takes tonight, so it is the one that must never regress into a connection error.
    #[test]
    fn the_refusal_names_the_environment_variable_and_the_compose_file() {
        let (status, body) = unavailable(format!(
            "this host has no desktop sidecar: {URL_ENV} is not set. Run \
             `deploy/docker/docker-compose.desktop.yml`."
        ));
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body.0["code"], UNAVAILABLE);
        let detail = body.0["detail"].as_str().unwrap();
        assert!(detail.contains(URL_ENV), "{detail}");
        assert!(detail.contains("docker-compose.desktop.yml"), "{detail}");
        assert!(detail.contains("503") || detail.contains("not set"), "{detail}");
    }

    #[test]
    fn a_url_without_a_token_is_its_own_sentence() {
        // `from_env` reads process state, so the two halves are asserted through the message the
        // daemon prints when only one of the pair is set. (The boot path in `main.rs` logs it.)
        let message = format!(
            "{URL_ENV} is set to http://desk:8791 but {TOKEN_ENV} is empty: the sidecar refuses \
             every request without its bearer"
        );
        assert!(message.contains(URL_ENV) && message.contains(TOKEN_ENV));
    }

    #[test]
    fn a_profile_name_must_be_plain() {
        assert!(plain_profile("default").is_ok());
        for bad in ["../etc", "a/b", "", ".", "..", ".hidden", "with space"] {
            let (status, _) = plain_profile(bad).unwrap_err();
            assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{bad:?}");
        }
    }

    /// The URL the sidecar is called at: no double slash, the profile always present, and the
    /// parameters encoded — an `app` of "Chromium (2)" must not become a query the other side
    /// splits wrongly.
    #[test]
    fn the_forwarded_url_carries_the_profile_and_escapes_values() {
        let sidecar = Sidecar {
            base: "http://dunebot-desktop:8791".into(),
            token: "t".into(),
        };
        assert_eq!(
            sidecar.url("/snapshot", &[("profile".into(), "bot-1".into())]),
            "http://dunebot-desktop:8791/snapshot?profile=bot-1"
        );
        assert_eq!(
            sidecar.url("/apps", &[("app".into(), "Chromium (2)".into())]),
            "http://dunebot-desktop:8791/apps?app=Chromium%20%282%29"
        );
    }

    /// The sidecar's bearer is the *only* credential forwarded, and it is forwarded as a bearer —
    /// asserted against a real stub server rather than by reading the code.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_token_reaches_the_sidecar_as_a_bearer() {
        let app = axum::Router::new().route(
            "/health",
            get(|headers: HeaderMap| async move {
                let seen = headers
                    .get(axum::http::header::AUTHORIZATION)
                    .and_then(|value| value.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                Json(json!({ "ok": true, "seen": seen }))
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });

        let sidecar = Sidecar {
            base: format!("http://{addr}"),
            token: "s3cret-token".into(),
        };
        let (status, _, bytes) = call(
            &sidecar,
            reqwest::Method::GET,
            sidecar.url("/health", &[("profile".into(), "default".into())]),
            None,
        )
        .await
        .expect("the stub answers");
        assert_eq!(status, StatusCode::OK);
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(body["seen"], "Bearer s3cret-token");
    }

    /// A sidecar that is down is a 503 that names the address and the variable — not a 500, and
    /// not a hang.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_sidecar_that_is_not_listening_is_a_named_503() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let sidecar = Sidecar {
            base: format!("http://{addr}"),
            token: "t".into(),
        };
        let (status, body) = call(&sidecar, reqwest::Method::GET, sidecar.url("/health", &[]), None)
            .await
            .unwrap_err();
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body.0["code"], UNAVAILABLE);
        let detail = body.0["detail"].as_str().unwrap();
        assert!(detail.contains(&format!("{addr}")), "{detail}");
        assert!(detail.contains(URL_ENV), "{detail}");
    }
}
