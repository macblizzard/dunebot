//! The provider surface: each harness driver, the models it offers, and the sign-in that gives it a
//! credential. A row carries no secret and no base URL — only whether this host can run the driver,
//! and what it says it can do.
//!
//! Sign-in is deliberately a host operation: one key per driver, written where the CLI reads it, and
//! answered only as a mask. A client can pick among what is already authenticated, and is told
//! plainly when a driver has no credential (`provider_not_authenticated`) rather than shown an empty
//! list.

use crate::harness::drivers;
use crate::harness::login::{self, LoginError};
use crate::routes::{require_device, AppState};
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::Json;
use serde_json::{json, Value};
use std::sync::Arc;

type Fail = (StatusCode, Json<Value>);

// ---------------------------------------------------------------------------------------------
// The host's harnesses: the Providers panel
// ---------------------------------------------------------------------------------------------
//
// `GET /v1/providers` has one row per driver in `drivers::DRIVERS`, each with its own login — the
// Providers panel draws exactly that.

fn login_fail(error: LoginError) -> Fail {
    let status = StatusCode::from_u16(error.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    (status, Json(json!({"detail": error.message, "error": error.code})))
}

fn path_env() -> Option<std::ffi::OsString> {
    std::env::var_os("PATH")
}

/// `GET /v1/providers` — exactly three drivers, in table order, each with what it takes to run and to
/// sign in. No subprocess beyond a cached `<program> --version`, and no secret of any kind.
pub async fn list_drivers(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let path = path_env();
    let rows: Vec<Value> = drivers::DRIVERS
        .iter()
        .map(|driver| login::view(&st.home, driver, path.as_deref()))
        .collect();
    Ok(Json(json!({
        "drivers": rows,
        "count": rows.len(),
    })))
}

/// `GET /v1/providers/{id}/models` — that driver's own catalogue, from `model_catalogue` (the driver's
/// CLI, its config, or the labelled stub when it has told us nothing).
pub async fn driver_models(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let driver = login::driver(&id).map_err(login_fail)?;
    let catalogue = crate::model_catalogue::catalogue(&st.home, driver.id);
    Ok(Json(catalogue.to_json(None, None)))
}

/// `POST /v1/providers/{id}/login` — start the driver's own login. 202 with the link and/or code,
/// which is what the app shows.
pub async fn login_start(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<(StatusCode, Json<Value>), Fail> {
    require_device(&st, &headers)?;
    let path = path_env();
    let started = login::start(&st.home, &id, path.as_deref()).map_err(login_fail)?;
    Ok((
        StatusCode::ACCEPTED,
        Json(json!({
            "login_id": started.login_id,
            "url": started.url,
            "code": started.code,
            "instructions": started.instructions,
        })),
    ))
}

/// `GET /v1/providers/{id}/login/{login_id}` — where the flow is: `pending`, `ready` with the account
/// it reports, or `none` with one sentence saying why it stopped.
pub async fn login_status(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((id, login_id)): Path<(String, String)>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let path = path_env();
    let status = login::status(&st.home, &id, &login_id, path.as_deref()).map_err(login_fail)?;
    Ok(Json(json!({
        "state": status.state,
        "account": status.account,
        "detail": status.detail,
    })))
}

/// `POST /v1/providers/{id}/login/cancel` — stop the driver's flow; the answer is the state it
/// stopped in. One flow per driver, so the path needs no login id.
pub async fn login_cancel(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let status = login::cancel(&st.home, &id).map_err(login_fail)?;
    Ok(Json(json!({
        "state": status.state,
        "account": status.account,
        "detail": status.detail,
    })))
}

/// `PUT /v1/providers/{id}/providers/{provider}` — write one key where that CLI reads it. The body is
/// `{key}`; the answer carries the provider and a mask, never the value.
pub async fn put_provider_key(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((id, provider)): Path<(String, String)>,
    body: axum::body::Bytes,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let body: login::KeyBody = serde_json::from_slice(&body).map_err(|_| {
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "detail": "body must be a JSON object with `key`",
                "error": "invalid_body",
            })),
        )
    })?;
    let path = path_env();
    let written = login::set_key(&st.home, &id, &provider, &body.key, path.as_deref())
        .map_err(login_fail)?;
    Ok(Json(json!({
        "driver": written.driver,
        "provider": written.provider,
        "mask": written.mask,
        "stored": written.stored,
        "path": written.path,
    })))
}

/// `DELETE /v1/providers/{id}/providers/{provider}` — clear one key.
pub async fn delete_provider_key(
    State(st): State<Arc<AppState>>,
    headers: HeaderMap,
    Path((id, provider)): Path<(String, String)>,
) -> Result<Json<Value>, Fail> {
    require_device(&st, &headers)?;
    let deleted = login::delete_key(&st.home, &id, &provider).map_err(login_fail)?;
    Ok(Json(json!({
        "driver": deleted.driver,
        "provider": deleted.provider,
        "deleted": deleted.deleted,
        "cleared": deleted.cleared,
    })))
}
